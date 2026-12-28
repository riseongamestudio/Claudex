//! Every main screen with realistic rows, for judging the look as a whole.
//! CLAUDEX_GALLERY_REVIEW=1 cargo run --example offscreen_review -- target/gallery
use super::*;
use serde_json::json;

fn scale(w: &MinimalSoftwareWindow, factor: f32) {
    w.dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: factor,
    });
}

fn row(id: &str, title: &str, kind: &str, age: i32, state: &str) -> Session {
    Session {
        id: id.into(),
        title: title.into(),
        kind: kind.into(),
        active: state == "active",
        pending: state == "pending",
        unread: state.starts_with("unread"),
        since: if state == "active" {
            FIXTURE_NOW - age
        } else {
            0
        },
        updated: if age < 3600 {
            format!("{} phút trước", age / 60)
        } else {
            format!("{} giờ trước", age / 3600)
        }
        .into(),
        updated_epoch: FIXTURE_NOW - age,
        behind: state.contains("behind"),
        ..Default::default()
    }
}

fn chat() -> Vec<Message> {
    let text = |who: &str, body: &str, time: &str| {
        display::message((
            who.into(),
            body.into(),
            String::new(),
            String::new(),
            time.into(),
        ))
    };
    let action = |id: &str, title: &str, kind: &str, seconds: f64, status: &str| {
        display::message((
            "Codex".into(),
            title.into(),
            "action".into(),
            serde_json::json!({"id":id,"kind":kind,"detail":"","seconds":seconds,"status":status})
                .to_string(),
            String::new(),
        ))
    };
    display::grouped([
        text(
            "Bạn",
            "Đổi thời gian giữa hai lượt quét thành 5 phút, chạy lại test rồi báo kết quả.",
            "10:08",
        ),
        text(
            "Codex",
            "Mình sẽ đọc cấu hình hiện tại trước, sau đó sửa và chạy test.",
            "10:08",
        ),
        action("a", "Đọc tệp config.rs", "read", 0.4, "ok"),
        action("b", "Sửa 2 tệp", "edit", 1.2, "ok"),
        action("c", "cargo test --lib", "shell", 17.4, "ok"),
        text(
            "Codex",
            "## Đã đổi\n\nThời gian giữa hai lượt quét là **5 phút**.\n\n- `config.rs`: đổi giá trị mặc định\n- `poll.rs`: bỏ số viết cứng\n\n```rust\npub const POLL: Duration = Duration::from_secs(300);\n```\n\n### Kết quả\n\n| Nền tảng | Test | Ghi chú |\n|---|---|---|\n| Windows | 42 đạt | chạy 17 giây |\n| Android | 40 đạt | bỏ qua 2 test cần mạng |\n\n1. Đã sửa cấu hình\n2. Đã chạy lại test",
            "10:09",
        ),
        text("Bạn", "Chạy thử trên máy thật luôn nhé.", "10:12"),
        action("d", "Cài bản thử", "shell", 8.1, "ok"),
        action("e", "Mở ứng dụng", "shell", 2.0, "failed"),
        text(
            "Codex",
            "Cài được nhưng ứng dụng chưa mở. Mình đang xem nhật ký.",
            "10:13",
        ),
        action("f", "Đọc nhật ký", "shell", -1.0, "running"),
    ])
}

fn session_rows() -> Vec<Session> {
    vec![
        row("fixture-main", "Fish Sort", "Desktop", 9, "active"),
        row("p", "ABook Lead", "Desktop", 70, "pending"),
        row("o", "OrganiCat", "Desktop", 32, "active"),
        row("u", "Main", "Claude", 1020, "unread behind"),
        row("k", "Publisher", "Desktop", 3700, "behind"),
        row(
            "l",
            "Đọc COMMON.md rồi kiểm tra README của cả nhóm",
            "CLI",
            5400,
            "",
        ),
        row("m", "ABook Model Research", "Claude CLI", 7300, ""),
        row("n", "Harvey the 2nd", "Agent", 9000, ""),
        row("q", "Ads", "Claude", 11000, ""),
        row("r", "Trò chuyện viết truyện", "Desktop", 14500, ""),
    ]
}

/// Accounts and numbers through the code that shows them, at a fixed place in
/// every state they can be in.
fn balances(ui: &App, out: &Path) {
    let now = session_list::now() as i64;
    let names = [
        "an", "binh", "chi", "dung", "giang", "ha", "khanh", "linh", "minh", "nam",
    ];
    let codex: Vec<_> = (0..34)
        .map(|i| {
            let (short, week) = match i % 7 {
                0 | 1 => (100 - i, 90 - 2 * i),
                2 => (45 + i, 40),
                3 | 4 => (0, 50),
                5 => (80, 0),
                _ => (62, 71),
            };
            json!({"id":format!("c{i}"),"name":format!("{}.riseon{i}@vidu.vn", names[i as usize % 10]),
                "workspace":(["Nhà","Xưởng","Studio"][i as usize % 3]),
                "quota":[short,week],"reset":[now + 900 + 700 * (i as i64 % 15),now + 86_400 * (1 + i as i64 % 6)],
                "auth":i == 13 || i == 27,"auth_until":now + 600})
        })
        .collect();
    let claude = [
        json!({"id":"a","name":"mot@vidu.vn","workspace":"Pro","quota":[72,41],"reset":[now + 5000,now + 300_000],"current":true}),
        json!({"id":"b","name":"hai@vidu.vn","workspace":"Pro","quota":[40,25],"reset":[now + 9000,now + 200_000]}),
    ];
    account_list::bind(ui, out.join("account-view.json"));
    account_list::publish(ui, &json!({"now":now,"accounts":codex}));
    account_list::publish_claude(ui, &json!({"accounts":claude}));
    let _ = std::fs::remove_file(out.join("statistics-view.json"));
    statistics::bind(ui, out.join("statistics-view.json"), |_| Err("".into()));
    statistics::preview(ui, &usage());
}
fn usage() -> serde_json::Value {
    let day = |i: i64| {
        let at = when::local(FIXTURE_NOW as i64 - (6 - i) * 86_400);
        at.format("%Y-%m-%d").to_string()
    };
    let mut cells = Vec::new();
    for i in 0..7 {
        let busy = [5, 9, 7, 3, 10, 12, 6][i as usize];
        for (owner, model, share, bad) in [
            ("codex", "gpt-6.1-sol", 410, 2),
            ("codex", "gpt-6.1-terra", 160, 1),
            ("codex", "gpt-6.1-luna", 40, 0),
            ("claude", "claude-opus-5-6", 300, 1),
            ("claude", "claude-sonnet-5-6", 190, 40),
            ("claude", "claude-haiku-5-5", 12, 0),
        ] {
            let count = busy * share;
            cells.push(json!([
                day(i),
                owner,
                model,
                count,
                count * bad / 100,
                count * 812
            ]));
        }
    }
    json!({"axis":(0..7).map(day).collect::<Vec<_>>(),"cells":cells,"reading":null})
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    Rc::new(VecModel::from(rows)).into()
}

const DESKTOP: (u32, u32) = (1650, 1140);
const PHONE: (u32, u32) = (786, 1704);

/// A fresh window per state, so no overlay leaks into the next shot.
struct Shot<'a> {
    ui: App,
    w: Rc<MinimalSoftwareWindow>,
    out: &'a Path,
    mobile: bool,
}

impl<'a> Shot<'a> {
    fn new(out: &'a Path, mobile: bool) -> Self {
        let ui = app();
        let w = last_window();
        slash::bind(&ui);
        crate::selection::bind(&ui);
        ui.global::<ApkActions>().set_mobile(mobile);
        ui.global::<Theme>().set_light(light());
        ui.set_sessions(model(session_rows()));
        ui.set_selected_title("Fish Sort".into());
        ui.set_messages(model(chat()));
        balances(&ui, out);
        ui.set_draft("".into());
        ui.set_session_options(ViewOptions {
            sections: true,
            density: 1,
            ..Default::default()
        });
        ui.set_mobile_layout(mobile);
        ui.set_sidebar_collapsed(mobile);
        scale(&w, if mobile { 2.0 } else { 1.5 });
        ui.show().unwrap();
        if !mobile {
            ui.window().set_size(slint::LogicalSize::new(1100., 760.));
        }
        let shot = Self { ui, w, out, mobile };
        shot.step(900);
        shot
    }
    fn size(&self) -> (u32, u32) {
        if self.mobile { PHONE } else { DESKTOP }
    }
    fn step(&self, ms: u64) {
        let (width, height) = self.size();
        step_frames_by(&self.w, width, height, ms, 90);
    }
    fn view(&self, view: &str) {
        if self.mobile {
            self.ui.set_sidebar_collapsed(false);
            self.step(500);
            let i = ["accounts", "stats", "settings"]
                .iter()
                .position(|v| *v == view)
                .unwrap();
            click(&self.w, 14. + 91. * (i as f32 + 1.5), 38.);
        } else {
            self.ui.set_current_view(view.into());
        }
        self.step(700);
    }
    fn empty_chat(&self) {
        self.ui.set_messages(model(Vec::<Message>::new()));
        self.ui.set_turn_active(false);
        let mut rows = session_rows();
        rows[0] = row("fixture-main", "Fish Sort", "Desktop", 120, "");
        self.ui.set_sessions(model(rows));
    }
    fn shot(&self, name: &str) {
        self.step(900);
        let (width, height) = self.size();
        let prefix = if self.mobile { "m" } else { "d" };
        save(
            &self.w,
            self.out,
            &format!("{prefix}-x-{name}"),
            width,
            height,
        );
        self.ui.hide().unwrap();
    }
}

fn picture(width: u32, height: u32) -> slint::Image {
    let mut buffer = slint::SharedPixelBuffer::<Rgb8Pixel>::new(width, height);
    for (i, p) in buffer.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i as u32 % width, i as u32 / width);
        *p = Rgb8Pixel {
            r: (60 + x * 160 / width) as u8,
            g: (90 + y * 120 / height) as u8,
            b: 150,
        };
    }
    slint::Image::from_rgb8(buffer)
}

fn tile(kind: &str, label: &str) -> MediaTile {
    MediaTile {
        kind: kind.into(),
        ref_id: label.into(),
        preview: if kind == "image" {
            picture(320, 200)
        } else {
            Default::default()
        },
        label: label.into(),
    }
}

fn plain(who: &str, body: &str, time: &str) -> Message {
    display::message((
        who.into(),
        body.into(),
        String::new(),
        String::new(),
        time.into(),
    ))
}

/// Two fingers make a picture larger; the one that lifts last does not close it.
fn viewer(s: &Shot) {
    use i_slint_core::{
        input::{TouchHistory, TouchPhase},
        lengths::LogicalPoint,
        platform::InternalEvent,
    };
    let closed = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = closed.clone();
    s.ui.on_close_media(move || seen.set(seen.get() + 1));
    s.ui.set_media_viewer_kind("image".into());
    s.ui.set_media_viewer_image(picture(1200, 400));
    s.ui.set_media_viewer_ready(true);
    s.ui.set_media_viewer_zoom(1.);
    s.ui.set_media_viewer_visible(true);
    s.shot("viewer");
    let touch = |id: i32, x: f32, y: f32, phase| {
        s.w.dispatch_event(WindowEvent::internal(InternalEvent::Touch {
            id,
            position: LogicalPoint::new(x, y),
            phase,
            event_time: None,
            history: TouchHistory::default(),
        }));
        s.step(16);
    };
    let size = s.w.size().to_logical(s.w.scale_factor());
    let (x, y) = (size.width / 2., size.height / 2.);
    touch(0, x - 30., y, TouchPhase::Started);
    touch(1, x + 30., y, TouchPhase::Started);
    for n in 1..=9 {
        let n = n as f32;
        touch(0, x - 30. - 7. * n, y - 4. * n, TouchPhase::Moved);
        touch(1, x + 30. + 7. * n, y + 4. * n, TouchPhase::Moved);
    }
    touch(1, x + 93., y + 36., TouchPhase::Ended);
    touch(0, x - 93., y - 36., TouchPhase::Ended);
    let zoom = s.ui.get_media_viewer_zoom();
    assert!(
        (2.4..3.).contains(&zoom),
        "the fingers went 2.7 times as far apart since they were told from taps, the picture grew {zoom} times"
    );
    assert_eq!(closed.get(), 0, "lifting the fingers closed the picture");
    s.shot("viewer-pinched");
    touch(0, x, y, TouchPhase::Started);
    for n in 1..=8 {
        touch(0, x + 12. * n as f32, y, TouchPhase::Moved);
    }
    touch(0, x + 96., y, TouchPhase::Ended);
    s.shot("viewer-moved");
}

fn overlays(out: &Path, mobile: bool) {
    let shot = || Shot::new(out, mobile);
    let (bubble, group) = if mobile {
        ((250., 472.), (97., 546.))
    } else {
        ((955., 430.), (400., 498.))
    };

    let s = shot();
    viewer(&s);

    let s = shot();
    s.ui.set_running_agents(2);
    s.ui.set_turn_menu(true);
    s.shot("turn-menu");

    let s = shot();
    s.ui.set_turn_active(false);
    s.ui.set_resume_turn("turn".into());
    s.ui.set_turn_error("Không nén được ngữ cảnh: máy chủ từ chối yêu cầu.".into());
    s.ui.set_turn_menu(true);
    s.shot("turn-menu-idle-error");

    let s = shot();
    let position = slint::LogicalPosition::new(bubble.0, bubble.1);
    s.w.dispatch_event(WindowEvent::WindowActiveChanged(true));
    s.w.dispatch_event(WindowEvent::PointerMoved { position });
    s.w.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Right,
    });
    s.w.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Right,
    });
    s.shot("message-menu");

    let s = shot();
    if mobile {
        s.ui.set_sidebar_collapsed(false);
    }
    s.ui.invoke_show_list_menu();
    s.shot("session-menu");

    let s = shot();
    s.view("accounts");
    s.ui.global::<Fleet>().invoke_toggle("claude:b".into());
    s.shot("account-open");

    let s = shot();
    let pick = |s: &Shot, names: &[&str], at: usize, access: &[(&str, &str)]| {
        let names: Vec<String> = names.iter().map(|name| name.to_string()).collect();
        let texts = |all: Vec<&str>| model(all.into_iter().map(Into::into).collect());
        s.ui.set_model_choices(model(names.iter().map(Into::into).collect()));
        s.ui.set_model_families(crate::model_family::families(&names));
        s.ui.set_model_family(crate::model_family::family_of(&names, at));
        s.ui.set_picked_version(crate::model_family::version_of(&names[at]).into());
        s.ui.set_model_index(at as i32);
        s.ui.set_model_used(0);
        s.ui.set_model_name(names[0].as_str().into());
        s.ui.set_effort_name("Medium".into());
        s.ui.set_effort_used(1);
        s.ui.set_access_choices(texts(access.iter().map(|row| row.0).collect()));
        s.ui.set_access_about(texts(access.iter().map(|row| row.1).collect()));
        s.ui.set_access_index(access.len() as i32 - 1);
        s.ui.set_access_now(access.last().unwrap().0.into());
    };
    let claude = [
        "Opus 5.6",
        "Sonnet 5.6",
        "Fable 5.2",
        "Haiku 5.5",
        "Opus 5.5",
        "Sonnet 5.5",
        "Fable 5.1",
        "Haiku 4.5",
        "Sonnet 5",
        "Opus 5",
    ];
    let modes = [
        ("Lập kế hoạch", "Chỉ đọc và lên kế hoạch, chưa sửa gì"),
        ("Hỏi từng việc", "Hỏi trước khi sửa tệp hay chạy lệnh"),
        ("Tự sửa tệp", "Tự sửa tệp, vẫn hỏi trước khi chạy lệnh"),
        ("Tự động", "Tự làm, chỉ dừng ở việc rủi ro"),
        ("Toàn quyền", "Chạy lệnh và sửa tệp mà không hỏi"),
    ];
    let levels = || {
        let names = ["Low", "Medium", "High", "Extra High", "Max"];
        model(names.into_iter().map(Into::into).collect())
    };
    pick(&s, &claude, 0, &modes);
    s.ui.set_effort_choices(levels());
    s.ui.set_effort_index(1);
    s.ui.set_picker_visible(true);
    s.shot("picker-claude");
    let s = shot();
    pick(&s, &claude, 5, &modes);
    s.ui.set_effort_choices(levels());
    s.ui.set_effort_index(3);
    s.ui.set_picker_visible(true);

    s.ui.set_access_open(true);
    s.shot("picker-changed");
    let s = shot();
    let codex = [
        "GPT 6.1 Sol",
        "GPT 6.1 Terra",
        "GPT 6.1 Luna",
        "GPT 5.5 Codex",
    ];
    pick(&s, &codex, 0, &modes[4..]);
    s.ui.set_effort_used(2);
    s.ui.set_effort_choices(model(vec![
        "Low".into(),
        "Medium".into(),
        "High".into(),
        "Extra high".into(),
    ]));
    s.ui.set_effort_name("High".into());
    s.ui.set_effort_index(2);
    s.ui.set_picker_visible(true);
    s.shot("picker");

    let s = shot();
    s.ui.set_goal_status("active".into());
    s.ui.set_goal_title(
        "Đưa thời gian giữa hai lượt quét về 5 phút, test đạt trên Windows và Android".into(),
    );
    s.ui.set_goal_visible(true);
    s.shot("goal");

    let s = shot();
    s.ui.set_context_used("182.400".into());
    s.ui.set_context_limit("272.000".into());
    s.ui.set_context_ratio(0.67);
    s.ui.set_context_open(true);
    s.shot("context");

    let s = shot();
    let worker = |id: &str, title: &str, sub: &str, meta: &str, active, failed| InspectorRow {
        id: id.into(),
        title: title.into(),
        subtitle: sub.into(),
        meta: meta.into(),
        active,
        failed,
        ..Default::default()
    };
    s.ui.set_inspector_rows(model(vec![
        worker(
            "1",
            "Kiểm thử Windows",
            "Đang chạy cargo test",
            "2 phút",
            true,
            false,
        ),
        worker(
            "2",
            "Dựng bản Android",
            "Lỗi ký gói: thiếu keystore",
            "8 phút",
            false,
            true,
        ),
        worker(
            "3",
            "Rà soát tài liệu README và COMMON.md của cả nhóm trước khi phát hành",
            "Đã xong, không có thay đổi nào cần gộp thêm vào nhánh chính",
            "1 giờ",
            false,
            false,
        ),
    ]));
    s.ui.set_inspector_open(true);
    s.shot("inspector-rows");

    let s = shot();
    s.ui.set_inspector_open(true);
    s.shot("inspector-empty");

    let hit = |who: &str, at: &str, snippet: &str| SearchHit {
        who: who.into(),
        at: at.into(),
        snippet: snippet.into(),
    };
    let s = shot();
    s.ui.set_find_open(true);
    s.step(400);
    s.ui.set_find_query("test".into());
    s.ui.set_find_hits(model(vec![
        hit(
            "Bạn",
            "10:08",
            "Đổi thời gian giữa hai lượt quét thành 5 phút, chạy lại test rồi báo kết quả.",
        ),
        hit(
            "Codex",
            "10:08",
            "Mình sẽ đọc cấu hình hiện tại trước, sau đó sửa và chạy test.",
        ),
        hit("Codex", "10:09", "Đã chạy lại test"),
    ]));
    s.shot("find-results");

    let s = shot();
    s.ui.set_find_open(true);
    s.step(400);
    s.ui.set_find_query("không có từ này".into());
    s.shot("find-none");

    let s = shot();
    let mut rows = session_rows();
    rows[0] = row("fixture-main", "Fish Sort", "Desktop", 9, "pending");
    s.ui.set_sessions(model(rows));
    s.step(400);
    let option = |label: &str, description: &str, selected| QuestionOption {
        label: label.into(),
        description: description.into(),
        selected,
    };
    s.ui.set_question_cards(model(vec![QuestionCard {
        signature: "q".into(),
        delivery: "".into(),
        can_answer: true,
        answer_valid: true,
        items: model(vec![
            QuestionItem {
                id: "where".into(),
                title: "Bạn muốn chạy thử bản này ở đâu trước?".into(),
                header: "Thiết bị".into(),
                options: model(vec![
                    option("Máy Windows", "Nhanh nhất, có sẵn nhật ký", true),
                    option("Điện thoại Android", "Cần cắm cáp và bật gỡ lỗi USB", false),
                ]),
                is_other: true,
                ..Default::default()
            },
            QuestionItem {
                id: "note".into(),
                title: "Ghi chú thêm cho lần phát hành".into(),
                header: "Ghi chú".into(),
                ..Default::default()
            },
        ]),
    }]));
    s.shot("question");

    let s = shot();
    s.w.dispatch_event(WindowEvent::WindowActiveChanged(true));
    click(&s.w, group.0, group.1);
    s.shot("actions-open");

    opened_actions(&shot);

    let long = (1..=14)
        .map(|i| format!("Đoạn {i}. Mình đã rà cấu hình, lịch quét và phần ghi nhật ký; mọi thay đổi đều nằm trong `poll.rs`, không đụng tới giao diện hay dữ liệu tài khoản."))
        .collect::<Vec<_>>()
        .join("\n\n");
    let url = "https://example.com/bao-cao/rat-dai/khong-co-khoang-trang/0123456789abcdef0123456789abcdef0123456789abcdef";
    let s = shot();
    s.ui.set_turn_active(false);
    s.ui.set_messages(model(vec![
        plain("Bạn", &format!("Xem giúp đường dẫn này {url}"), "10:20"),
        plain("Codex", &long, "10:21"),
    ]));
    s.ui.set_follow_end(false);
    s.ui.set_chat_position(0.);
    s.shot("long-message");

    let s = shot();
    s.ui.set_turn_active(false);
    let mut mine = plain("Bạn", "Gửi bạn ảnh chụp lỗi và tệp nhật ký.", "10:30");
    mine.media = model(vec![
        tile("image", "man-hinh.png"),
        tile("image", "man-hinh-loi.png"),
    ]);
    let mut reply = plain(
        "Codex",
        "Mình đã đóng gói bản sửa. Video quay lại thao tác và gói cài ở dưới.",
        "10:31",
    );
    reply.media = model(vec![tile("video", "quay-man-hinh.mp4")]);
    reply.apks = model(vec![
        ApkLink {
            name: "Claudex-arm64.apk".into(),
            path: "build/Claudex-arm64.apk".into(),
            tag: "APK".into(),
            web: false,
            summary: "24 MB · Mở vị trí".into(),
        },
        ApkLink {
            name: "Báo cáo kiểm thử đầy đủ trên cả hai nền tảng, bản dựng ngày 22 tháng 12.html"
                .into(),
            path: "https://example.com/report.html".into(),
            tag: "WEB".into(),
            web: true,
            summary: Default::default(),
        },
    ]);
    s.ui.set_messages(model(vec![mine, reply]));
    s.shot("attachments");

    let s = shot();
    s.ui.set_draft("Sửa thêm ba việc:\n1. đổi nhãn nút\n2. thêm test cho lịch quét\n3. cập nhật README\nRồi dựng bản Android.".into());
    s.ui.set_draft_files(model(vec![
        DraftFile {
            name: "man-hinh.png".into(),
            path: "fixture/man-hinh.png".into(),
            tile: tile("image", "man-hinh.png"),
        },
        DraftFile {
            name: "nhat-ky-chay-thu-ngay-22-12.log".into(),
            path: "fixture/nhat-ky.log".into(),
            tile: tile("", "nhat-ky-chay-thu-ngay-22-12.log"),
        },
    ]));
    s.ui.set_queued_count(2);
    s.ui.set_queued_preview(
        "Sau khi xong thì chạy lại toàn bộ test trên máy thật rồi báo cho mình biết".into(),
    );
    s.shot("composer-full");

    let s = shot();
    s.empty_chat();
    s.ui.set_history_ready(false);
    s.shot("history-loading");

    let s = shot();
    s.empty_chat();
    s.ui.set_history_ready(false);
    s.ui.set_history_error(true);
    s.ui.set_connection_status("Không đọc được lịch sử: máy chủ không phản hồi".into());
    s.shot("history-error");

    let none = |s: &Shot| {
        s.ui.set_selected_id("".into());
        s.ui.set_selected_title("Chọn một phiên".into());
        s.ui.set_messages(model(Vec::<Message>::new()));
        s.ui.set_turn_active(false);
        s.ui.set_goal_status("".into());
    };
    if !mobile {
        let s = shot();
        none(&s);
        s.shot("no-session");
    }

    let s = shot();
    none(&s);
    s.ui.set_sessions(model(Vec::<Session>::new()));
    s.ui.set_sidebar_collapsed(false);
    s.shot("empty-list");

    let lost = "Mất kết nối · đang tự kết nối lại";
    let s = shot();
    s.ui.set_connection_status(lost.into());
    s.shot("disconnected");
    if mobile {
        let s = shot();
        s.ui.set_connection_status(lost.into());
        s.ui.set_sidebar_collapsed(false);
        s.shot("disconnected-list");
    }

    let s = shot();
    s.ui.global::<Usage>().set_ready(false);
    s.view("stats");
    s.ui.global::<Usage>().set_failed(true);
    s.shot("stats-error");

    let s = shot();
    account_list::clear(&s.ui);
    account_list::notice(&s.ui, "Không cập nhật được tài khoản");
    s.view("accounts");
    s.shot("accounts-error");

    if !mobile {
        let addon = |title: &str, detail: &str, there: bool, action: &str| Addon {
            title: title.into(),
            detail: detail.into(),
            installed: there,
            action: action.into(),
            enabled: true,
        };
        let s = shot();
        s.ui.set_addons(model(vec![
            addon(
                "Điều khiển phiên Claude",
                "Nhắn tin, trả lời câu hỏi và dừng phiên Claude ngay trong Claudex",
                true,
                "Gỡ",
            ),
            addon(
                "Cầu nối Claude và Codex",
                "Cho phiên Claude và phiên Codex nhắn cho nhau",
                false,
                "Cài",
            ),
            addon(
                "Cockpit Tools",
                "Giữ tài khoản Codex và Claude, xem hạn mức, đổi tài khoản",
                true,
                "",
            ),
        ]));
        s.view("settings");
        s.shot("settings-addons");
    }

    if mobile {
        let s = shot();
        s.ui.set_paired(false);
        s.ui.set_connection_status("Chưa ghép nối".into());
        s.ui.set_sidebar_collapsed(false);
        s.shot("pairing");

        let s = shot();
        s.ui.set_paired(false);
        s.ui.set_connection_status("Chưa ghép nối".into());
        s.ui.set_sidebar_collapsed(false);
        s.ui.set_pairing_code("ABCD1234".into());
        s.ui.set_pairing_notice(
            "Mã ghép nối không đúng hoặc đã hết hạn. Lấy mã mới trên máy tính rồi thử lại.".into(),
        );
        s.shot("pairing-error");
    }
}

/// What an unfolded action shows, plus the folded cards around it.
fn opened_actions<'a>(shot: &dyn Fn() -> Shot<'a>) {
    let block = |kind: &str, title: &str, body: &str| ToolBlock {
        kind: kind.into(),
        title: title.into(),
        body: body.into(),
        ..Default::default()
    };
    let action = |id: &str, title: &str, kind: &str, brief: &str| {
        display::message((
            "Codex".into(),
            title.into(),
            "action".into(),
            serde_json::json!({"id":id,"kind":kind,"brief":brief,"seconds":1.4,"status":"ok","call_pos":id.len(),"outs":[]})
                .to_string(),
            String::new(),
        ))
    };
    let peer = |label: serde_json::Value, body: &str| {
        display::message((
            "Codex".into(),
            body.into(),
            "communication".into(),
            label.to_string(),
            "10:21".into(),
        ))
    };
    let prompt = "Kiểm tra ba kho mã rồi báo lại thay đổi trong ngày.\n\n1. Đọc nhật ký\n2. Chạy test\n3. Ghi kết quả vào báo cáo";
    let mut scheduled = plain("Hẹn giờ", prompt, "10:20");
    scheduled.author = "Hẹn giờ".into();
    let rows = vec![
        scheduled,
        action(
            "a",
            "Chạy lệnh",
            "shell",
            "cargo test --lib -- --nocapture poll::",
        ),
        peer(
            serde_json::json!({"direction":"outbound","status":"submitted","recipient_label":"Main · Claude","claude":"x"}),
            "Đã xong phần đọc cấu hình.",
        ),
        action("ab", "Sửa · poll.rs", "patch", "+3  −1"),
        plain(
            "Codex",
            "Đã sửa.\n\n```diff\n@@ -4 +4 @@\n fn wait() {\n-    sleep(60);\n+    sleep(300);\n }\n```\n\n| Máy | Đạt | Ghi chú |\n|---|--:|---|\n| Windows | 269 | chạy 2 giây trên máy đang bận |\n| Mac | 258 | |",
            "10:22",
        ),
        action(
            "abc",
            "Xem ảnh · man-hinh.png",
            "image",
            "D:/Temp/man-hinh.png",
        ),
    ];
    let mut image = block("image", "", "");
    image.picture = picture(900, 480);
    let details = [
        vec![
            block("command", "Lệnh", "cargo test --lib -- --nocapture poll::"),
            block(
                "output",
                "Kết quả",
                "running 2 tests\ntest poll::waits_five_minutes ... ok\ntest poll::stops_when_closed ... ok\n\ntest result: ok. 2 passed; 0 failed",
            ),
        ],
        vec![
            block("file", "Sửa · src/poll.rs", "+3  −1"),
            block("gap", "", "impl Poll"),
            block("same", "", "    fn wait(&self) {"),
            block("del", "", "        sleep(Duration::from_secs(60));"),
            block(
                "add",
                "",
                "        // Two scans are five minutes apart.\n        sleep(POLL);\n        self.log(\"scan\");",
            ),
            block("same", "", "    }"),
        ],
        vec![block("path", "Ảnh", "D:/Temp/man-hinh.png"), image],
    ];
    let s = shot();
    s.ui.set_turn_active(false);
    s.ui.set_draft("/".into());
    s.shot("slash");
    for open in 0..=3 {
        let s = shot();
        s.ui.set_turn_active(false);
        let detail = s.ui.global::<ToolDetail>();
        detail.set_family(display::code_family().into());
        let details = details.clone();
        detail.on_lookup(move |_, source, _, _| {
            let at: usize = source.split(':').next().unwrap().parse().unwrap();
            ToolDetails {
                ready: true,
                error: "".into(),
                blocks: model(details[at - 1].clone()),
            }
        });
        s.ui.set_messages(model(rows.clone()));
        s.w.dispatch_event(WindowEvent::WindowActiveChanged(true));
        s.step(600);
        if open > 0 {
            let mobile = s.mobile;
            let y = if mobile { MOBILE_ROWS } else { DESKTOP_ROWS }[open - 1];
            click(&s.w, if mobile { 97. } else { 480. }, y);
        }
        s.shot(&format!("details-{open}"));
    }
}
fn light() -> bool {
    std::env::var_os("CLAUDEX_GALLERY_LIGHT").is_some()
}
/// Where the three action rows of `opened_actions` are drawn.
const DESKTOP_ROWS: [f32; 3] = [140., 240., 598.];
const MOBILE_ROWS: [f32; 3] = [140., 249., 636.];

/// CLAUDEX_GALLERY_REVIEW picks a part (`pages`, `desktop`, `mobile`), so the
/// parts can run as separate processes. Any other value draws all of them.
pub fn run(out: &Path) {
    if std::env::var("CLAUDEX_GALLERY_REVIEW").is_ok_and(|only| only == "narrow") {
        return narrow(out);
    }
    match std::env::var("CLAUDEX_GALLERY_REVIEW").as_deref() {
        Ok("pages") => pages(out),
        Ok("lists") => {
            lists(out, false);
            lists(out, true);
        }
        Ok("desktop") => overlays(out, false),
        Ok("mobile") => overlays(out, true),
        Ok("details") => {
            opened_actions(&|| Shot::new(out, false));
            opened_actions(&|| Shot::new(out, true));
        }
        _ => {
            pages(out);
            overlays(out, false);
            overlays(out, true);
        }
    }
}

/// The screens that arrange things, in the states people see most.
/// The composer where there is little room: a bubble, a small phone.
fn narrow(out: &Path) {
    let s = Shot::new(out, true);
    s.ui.set_access_now("Toàn quyền".into());
    for (name, effort) in [("Opus 5.6", "Medium"), ("GPT 5.1 Codex Max", "Extra High")] {
        s.ui.set_model_name(name.into());
        s.ui.set_effort_name(effort.into());
        for wide in [400u32, 340, 290] {
            let (width, height) = (wide * 2, 1000);
            s.w.set_size(PhysicalSize::new(width, height));
            step_frames(&s.w, width, height, 900);
            save(
                &s.w,
                out,
                &format!("n-{}-{wide}", name.len()),
                width,
                height,
            );
        }
    }
    s.ui.hide().unwrap();
}

fn lists(out: &Path, mobile: bool) {
    let shot = || Shot::new(out, mobile);
    let s = shot();
    s.ui.set_sidebar_collapsed(false);
    s.shot("list");
    if !mobile {
        let s = shot();
        s.ui.set_sidebar_collapsed(true);
        s.shot("list-folded");
    }
    let s = shot();
    s.ui.set_sidebar_collapsed(false);
    s.ui.invoke_show_list_menu();
    s.shot("list-menu");
    let s = shot();
    s.view("accounts");
    s.shot("accounts");
    let s = shot();
    s.view("accounts");
    s.ui.global::<Fleet>().invoke_toggle("claude:b".into());
    s.shot("accounts-open");
    let menu = s.ui.global::<crate::Menu>();
    menu.set_right(360.);
    menu.set_top(300.);
    menu.invoke_open("accounts".into());
    s.shot("accounts-menu");
    // What it is narrowed to, each with its own list to choose another from.
    let s = shot();
    s.view("accounts");
    let menu = s.ui.global::<crate::Menu>();
    menu.set_right(360.);
    menu.set_top(300.);
    menu.invoke_open("accounts>Workspace".into());
    s.shot("accounts-workspaces");
    let s = shot();
    s.ui.set_sidebar_collapsed(false);
    s.ui.invoke_pick_chip("1:1".into());
    let menu = s.ui.global::<crate::Menu>();
    menu.set_right(260.);
    menu.set_top(150.);
    menu.invoke_open("sessions:Nơi chạy".into());
    s.shot("list-choices");
    for open in [false, true] {
        let s = shot();
        s.ui.set_session_readonly(true);
        s.ui.set_seen_model("GPT 6.3 Astra".into());
        s.ui.set_seen_effort("High".into());
        s.ui.set_seen_access("Toàn quyền".into());
        if open {
            s.ui.set_seen_goal("Dò lại mọi chương đã dịch rồi báo chỗ thiếu".into());
        }
        s.ui.set_context_open(open);
        s.shot(if open { "readonly-open" } else { "readonly" });
    }
    // A picture takes the room of its own shape, whatever that is.
    for (name, wide, tall) in [("wide", 900, 200), ("tall", 300, 1200), ("small", 120, 90)] {
        let s = shot();
        let mut pixels = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(wide, tall);
        for (i, p) in pixels.make_mut_slice().iter_mut().enumerate() {
            let on = (i as u32 % wide / 20 + i as u32 / wide / 20) % 2 == 0;
            *p = if on { [90, 140, 200] } else { [230, 220, 200] }.into();
        }
        s.ui.set_media_viewer_kind("image".into());
        s.ui.set_media_viewer_image(slint::Image::from_rgb8(pixels));
        s.ui.set_media_viewer_visible(true);
        s.shot(&format!("picture-{name}"));
    }
    let s = shot();
    s.view("stats");
    s.shot("stats");
    let s = shot();
    s.view("stats");
    let day = usage()["axis"][4].as_str().unwrap().to_owned();
    s.ui.global::<Usage>().invoke_pick_bar(day.into());
    s.shot("stats-day");
    let s = shot();
    let request = |chat: &str, code: &str, detail: &str| crate::RequestRow {
        time: "10:12:04 · 24/12".into(),
        chat: chat.into(),
        detail: detail.into(),
        code: code.into(),
        ok: code == "200",
    };
    s.view("accounts");
    s.ui.set_request_account(Account {
        id: "c0".into(),
        name: "an.riseon0@vidu.vn".into(),
        workspace: "Nhà".into(),
    });
    s.ui.set_request_rows(model(vec![
        request("Fish Sort", "200", "GPT 6.1 Sol · 3,2 giây"),
        request("OrganiCat", "429", "GPT 6.1 Sol · 0,4 giây · Hết hạn mức"),
        request("CLI · kiểm tra", "200", "GPT 6.1 Luna · 1,1 giây"),
    ]));
    s.ui.set_requests_open(true);
    s.shot("requests");
    let s = shot();
    let part = |title: &str, active: bool, failed: bool| crate::InspectorRow {
        id: "".into(),
        title: title.into(),
        subtitle: "Agent · kiểm tra".into(),
        meta: "Đã dừng · 10:12:04 · 24/12".into(),
        active,
        failed,
        ..Default::default()
    };
    s.ui.set_inspector_rows(model(vec![
        part("Orchid", true, false),
        part("Harvey", false, true),
        part("Linden", false, false),
    ]));
    s.ui.set_inspector_open(true);
    s.shot("inspector");
    s.ui.set_inspector_tab(3);
    let task = |id: &str, title: &str, meta: &str, active: bool, failed: bool| {
        crate::InspectorRow {
        id: id.into(),
        title: title.into(),
        subtitle: "cd rust-preview/native-ui; cargo test --release --all-targets 2>&1 | tail -40; echo \"xong: $?\"".into(),
        meta: meta.into(),
        active,
        failed,
        output: "   Compiling claudex-native-ui v0.3.0\n    Finished `release` profile [optimized] target(s) in 1m 43s\n     Running unittests src/main.rs\ntest result: ok. 344 passed; 0 failed".into(), ..Default::default() }
    };
    s.ui.set_inspector_rows(model(vec![
        task(
            "1",
            "Dựng Windows kèm đủ test",
            "Đang chạy · 3 phút 12 giây · 20:14:07 · 24/12",
            true,
            false,
        ),
        task(
            "2",
            "Chờ Mac nối lại rồi cài",
            "Đã xong · 2 phút 40 giây · 19:55:02 · 24/12",
            false,
            false,
        ),
        task(
            "3",
            "Chạy bộ kiểm trên bản tách",
            "Lỗi mã 101 · 1 phút 5 giây · 19:40:11 · 24/12",
            false,
            true,
        ),
    ]));
    s.ui.set_inspector_seen("1".into());
    s.shot("tasks");
    // An agent of Claude's opens where it is listed.
    let s = shot();
    s.ui.set_inspector_tab(0);
    let mut agent = task(
        "agent-1",
        "U4b màn Dự án mới",
        "Đang chạy · 07:06:37 · 25/12",
        true,
        false,
    );
    agent.subtitle = "Agent · Sonnet · high".into();
    agent.output = "Vừa làm\n• Read: create.slint\n• Bash: Chạy bộ thử đầu cuối\n\nNói gần nhất\nMàn đã khớp bản cũ, đang chạy lại 12 kịch bản.\n\nĐược giao\nLàm tiếp màn tạo dự án theo đề U4B.".into();
    let mut older = agent.clone();
    older.id = "agent-2".into();
    older.title = "U3a2: finish the project page".into();
    older.active = false;
    s.ui.set_inspector_rows(model(vec![agent, older]));
    s.ui.set_inspector_seen("agent-1".into());
    s.ui.set_inspector_open(true);
    s.shot("agents");
    // Words are selected by a press on them; the bar keeps clear of them.
    for (name, at, lines) in [
        (
            "select-mine",
            if mobile { (300., 472.) } else { (955., 430.) },
            0.,
        ),
        (
            "select-first",
            if mobile { (60., 86.) } else { (404., 75.) },
            0.,
        ),
        (
            "select-lines",
            if mobile { (60., 593.) } else { (400., 349.) },
            20.,
        ),
    ] {
        let s = shot();
        let p = |y: f32| slint::LogicalPosition::new(at.0, at.1 + y);
        let left = slint::platform::PointerEventButton::Left;
        use slint::platform::WindowEvent::{PointerMoved, PointerPressed, PointerReleased};
        s.w.dispatch_event(PointerMoved { position: p(0.) });
        for _ in 0..2 {
            s.w.dispatch_event(PointerPressed {
                position: p(0.),
                button: left,
            });
            if lines > 0. {
                s.w.dispatch_event(PointerMoved { position: p(lines) });
            }
            s.w.dispatch_event(PointerReleased {
                position: p(lines),
                button: left,
            });
            if lines > 0. {
                break;
            }
        }
        s.shot(name);
    }
    let s = shot();
    let mut waiting = display::message((
        "Bạn".into(),
        "sao chưa làm tiếp?".into(),
        String::new(),
        String::new(),
        String::new(),
    ));
    waiting.local_echo = true;
    waiting.time = "15:42 · 27/12".into();
    waiting.status = "queued".into();
    let rows = s.ui.get_messages();
    rows.as_any()
        .downcast_ref::<VecModel<Message>>()
        .unwrap()
        .push(waiting);
    s.ui.set_turn_active(true);
    s.ui.set_follow_end(true);
    s.shot("waiting");
    let s = shot();
    let place = |name: &str, title: &str| crate::ChatPlace {
        path: name.into(),
        name: name.into(),
        title: title.into(),
    };
    s.ui.set_codex_places(model(vec![
        place("Fish Sort", "Fish Sort"),
        place("Claudex", "Multi Claude Desktop"),
        place("abook", "ABook Lead"),
        place("b-n-ti-p-nh-n-2", "OrganiCat"),
    ]));
    s.ui.set_new_chat_open(true);
    assert!(s.ui.get_new_chat_folder().is_empty());
    s.shot("new-chat");
    s.ui.set_new_chat_claude(true);
    s.ui.set_claude_places(model(vec![
        place("ABook", "ABook Lead"),
        place("Claudex", "Claudex"),
    ]));
    // Loading Claude projects must leave the default choice as no project.
    assert!(s.ui.get_new_chat_folder().is_empty());
    s.shot("new-chat-claude");
    let s = shot();
    s.ui.set_turn_active(false);
    s.ui.set_turn_menu(true);
    s.shot("chat-menu");
    let s = shot();
    s.ui.set_running_tasks(2);
    s.ui.set_running_agents(1);
    s.shot("running");
    if mobile {
        // Read a little above the end over the keyboard; when it goes the end
        // stays at the bottom, with no gap under it.
        let s = shot();
        let rest = || s.ui.get_chat_visible() - s.ui.get_chat_height();
        s.ui.set_history_ready(true);
        step_frames_by(&s.w, PHONE.0, 1000, 300, 90);
        s.ui.set_follow_end(false);
        s.ui.set_chat_position(rest() + 8.);
        step_frames_by(&s.w, PHONE.0, 1000, 300, 90);
        s.step(300);
        assert!(rest() < -8., "the chat is too short to tell");
        assert!((s.ui.get_chat_position() - rest()).abs() < 1.);
        assert!(s.ui.get_follow_end());
        s.ui.hide().unwrap();
    }
    // All of it on one line of the narrowest phones.
    for width in if mobile { &[360, 320][..] } else { &[] } {
        let s = shot();
        scale(&s.w, PHONE.0 as f32 / *width as f32);
        s.ui.set_running_tasks(2);
        s.ui.set_running_agents(1);
        s.shot(&format!("running-{width}"));
    }
    let s = shot();
    s.ui.set_notifications_enabled(true);
    s.ui.set_notice_sources(3 + 16);
    s.view("settings");
    s.shot("settings");
}

fn pages(out: &Path) {
    let ui = app();
    let w = last_window();
    ui.global::<Theme>().set_light(light());
    let mon = fixture_monitor(&ui);
    mon.global::<Theme>().set_light(false);
    let mw = last_window();
    ui.set_sessions(model(session_rows()));
    ui.set_selected_title("Fish Sort".into());
    ui.set_messages(Rc::new(VecModel::from(chat())).into());
    ui.set_draft("".into());
    balances(&ui, out);
    mon.global::<Pools>()
        .set_rows(ui.global::<Pools>().get_rows());
    scale(&w, 1.5);
    scale(&mw, 1.5);
    mon.show().unwrap();
    step_frames(&mw, 540, 504, 600);
    save(&mw, out, "monitor", 540, 504);
    step_frames(&mw, 462, 486, 300);
    save(&mw, out, "monitor-small", 462, 486);
    step_frames(&mw, 540, 504, 300);
    click(&mw, 272., 24.);
    step_frames(&mw, 540, 540, 700);
    save(&mw, out, "d-x-monitor-settings", 540, 540);
    ui.show().unwrap();
    ui.window().set_size(slint::LogicalSize::new(1100., 760.));
    step_frames(&w, 1650, 1140, 1200);
    save(&w, out, "d-chat", 1650, 1140);
    for view in ["accounts", "stats", "settings"] {
        ui.set_current_view(view.into());
        step_frames(&w, 1650, 1140, 700);
        save(&w, out, &format!("d-{view}"), 1650, 1140);
    }
    ui.set_current_view("sessions".into());
    ui.set_mobile_layout(true);
    ui.set_sidebar_collapsed(true);
    scale(&w, 2.0);
    step_frames(&w, 786, 1704, 800);
    save(&w, out, "m-chat", 786, 1704);
    ui.set_sidebar_collapsed(false);
    step_frames(&w, 786, 1704, 800);
    save(&w, out, "m-sessions", 786, 1704);
    for (i, view) in ["accounts", "stats", "settings"].iter().enumerate() {
        click(&w, 14. + 91. * (i as f32 + 1.5), 38.);
        step_frames(&w, 786, 1704, 700);
        save(&w, out, &format!("m-{view}"), 786, 1704);
        click(&w, 30., 24.);
        step_frames(&w, 786, 1704, 700);
    }
    ui.hide().unwrap();
    mon.hide().unwrap();
}
