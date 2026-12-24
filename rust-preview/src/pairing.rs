use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use dioxus::prelude::*;
#[path = "pairing_backend.rs"]
mod backend;
use backend::{Command, Controller, View};

// Keep one pairing controller for the entire desktop process.  Recreating it
// on a root-component remount can briefly drop the listener while the UI is
// still visible, which makes a paired phone report a timeout after restart.
static PROCESS_CONTROLLER: std::sync::OnceLock<Controller> = std::sync::OnceLock::new();

fn pairing_qr(address: &str, code: &str) -> Result<String, String> {
    // No URI is opened and the secret is never sent to an image/QR service.
    let bytes = serde_json::to_vec(
        &serde_json::json!({"v":1,"app":"cockdex","address":address,"code":code}),
    )
    .map_err(|_| "Không tạo được mã QR")?;
    let payload = format!("cockdex-pair:1:{}", URL_SAFE_NO_PAD.encode(bytes));
    let qr = qrcode::QrCode::with_error_correction_level(payload.as_bytes(), qrcode::EcLevel::M)
        .map_err(|_| "Không tạo được mã QR")?;
    Ok(qr
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(220, 220)
        .build())
}

// Keep the listener alive while the settings page is closed.
pub fn use_host() {
    // The pairing host is a process-lifetime service.  Do not gate it on
    // `DesktopContext` discovery during the first render.  On a cold restart
    // Dioxus can mount the root before that context is available, which left
    // the desktop UI alive while the phone listener was never started.
    // Smoke/demo modes remain explicitly disabled.
    let inactive = std::env::args()
        .any(|a| matches!(a.as_str(), "--demo" | "--demo-html" | "--smoke" | "--check"));
    let controller = (!inactive).then(|| PROCESS_CONTROLLER.get_or_init(Controller::new).clone());
    use_context_provider(move || controller.clone());
}
#[component]
pub fn Pairing() -> Element {
    let controller = use_context::<Option<Controller>>();
    let inactive = controller.is_none();
    let mut view = use_signal(View::default);
    let mut reveal = use_signal(|| false);
    let mut show_lan = use_signal(|| false);
    let mut reveal_deadline = use_signal(|| None::<std::time::Instant>);
    let mut selected = use_signal(String::new);
    let poller = controller.clone();
    use_future(move || {
        let poller = poller.clone();
        async move {
            if let Some(controller) = poller {
                loop {
                    if reveal_deadline
                        .peek()
                        .is_some_and(|end| end <= std::time::Instant::now())
                    {
                        reveal.set(false);
                        reveal_deadline.set(None);
                    }
                    let next = controller.snapshot();
                    if *view.peek() != next {
                        view.set(next);
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                }
            }
        }
    });
    let current = view.read().clone();
    let choice = if selected.read().is_empty() {
        current.selected.clone()
    } else {
        selected.read().clone()
    };
    let auto = current.remote && current.online && (!show_lan() || current.endpoint.is_none());
    let destination = if auto {
        Some("auto".to_owned())
    } else {
        current.endpoint.clone()
    };
    let remote = controller.clone();
    let enable = controller.clone();
    let disable = controller.clone();
    let revoke = controller.clone();
    let revoke_off = controller.clone();
    rsx! {
        style { {include_str!("pairing.css")} }
        div { class: "pairing",
                div { class: "pairing-panel",
                    p { "Chỉ mở khi bạn bật. Thiết bị có mã ghép đôi có thể xem và điều khiển các phiên trên PC." }
                    if current.enabled {
                        label{class:"remoteSwitch",input{r#type:"checkbox",checked:current.remote,onchange:move|e|{reveal.set(false);show_lan.set(false);if let Some(c)=&remote{c.send(Command::Remote(e.checked()))}}} "Kết nối khác mạng"}
                        if current.remote{p{if current.online{"Đã bật tìm máy qua Internet."}else{"Đang khởi tạo kết nối Internet…"}}}
                        else{p{"Tùy chọn Internet dùng Iroh để tìm thiết bị và chuyển tiếp dữ liệu mã hóa khi cần."}}
                        if current.online && current.endpoint.is_some() {
                            div { class:"pairing-modes", role:"group", aria_label:"Cách ghép nối",
                                button { r#type:"button", aria_pressed:auto, onclick:move |_|show_lan.set(false), "Tự tìm PC" }
                                button { r#type:"button", aria_pressed:!auto, onclick:move |_|show_lan.set(true), "Mạng riêng" }
                            }
                        }
                        if let Some(endpoint) = destination {
                            label { "Địa chỉ PC" input { readonly: true, value: endpoint.clone(), "aria-label": "Địa chỉ PC" } }
                            button { r#type: "button", class: "pairing-secondary", "aria-expanded": reveal(),
                                onclick: move |_| {
                                    let showing = !reveal();
                                    reveal.set(showing);
                                    reveal_deadline.set(showing.then(||std::time::Instant::now()+std::time::Duration::from_secs(120)));
                                },
                                if reveal() { "Ẩn mã ghép đôi" } else { "Hiện mã ghép đôi" }
                            }
                            if reveal() {
                                if let Some(code)=current.code.as_deref(){
                                    match pairing_qr(&endpoint,code){
                                        Ok(svg)=>rsx!{div{class:"pairing-qr",role:"img",aria_label:"Mã QR ghép nối riêng tư",dangerous_inner_html:svg}p{class:"pairing-qr-caption","Trên điện thoại chọn Quét QR rồi Kết nối. Mã tự ẩn sau 2 phút."}},
                                        Err(error)=>rsx!{p{class:"pairing-error","{error}"}}
                                    }
                                }
                                label { "Mã riêng · chỉ chia sẻ với thiết bị của bạn"
                                    textarea { class: "pairing-code", readonly: true, rows: 3, value: current.code.clone().unwrap_or_default(), "aria-label": "Mã ghép đôi riêng" }
                                }
                            }
                        } else { p { class: "pairing-wait", "Đang chờ mạng riêng đã chọn. Không chia sẻ qua mạng khác." } }
                        div { class: "pairing-actions",
                            button { r#type: "button", onclick: move |_| { reveal.set(false); if let Some(c) = &disable { c.send(Command::Disable); } }, "Tắt chia sẻ" }
                            button { r#type: "button", class: "pairing-revoke", onclick: move |_| { reveal.set(false); if let Some(c) = &revoke { c.send(Command::Revoke); } }, "Thu hồi mã" }
                        }
                    } else {
                        label { "Mạng riêng trên PC"
                            select { value: choice.clone(), disabled: inactive || !current.loaded,
                                onchange: move |e| selected.set(e.value()),
                                option { value: "", disabled: true, "Chọn địa chỉ mạng" }
                                for interface in current.interfaces.iter() {
                                    option { value: interface.value(), "{interface.label()}" }
                                }
                            }
                        }
                        if current.loaded && current.interfaces.is_empty() { p { "Chưa có địa chỉ mạng riêng. Kết nối Wi-Fi hoặc Ethernet trước." } }
                        button { r#type: "button", class: "pairing-enable", disabled: inactive || choice.is_empty() || !current.loaded,
                            onclick: move |_| { if let Some(c) = &enable { c.send(Command::Enable(choice.clone())); } }, "Bật kết nối trên mạng này" }
                    }
                    if !current.enabled && current.has_pairing {
                        button { r#type: "button", class: "pairing-revoke", onclick: move |_| { reveal.set(false); if let Some(c) = &revoke_off { c.send(Command::Revoke); } }, "Thu hồi mã đã lưu" }
                    }
                    if let Some(error) = current.error { p { class: "pairing-error", role: "status", "{error}" } }
                    p { class: "pairing-note", "Mã được giữ trong kho khóa Windows/macOS. Địa chỉ được cập nhật khi mạng này đổi IP." }
                }
        }
    }
}
