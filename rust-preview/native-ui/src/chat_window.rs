//! What a window needs to show and answer a chat. The main window and the small
//! one beside a floating chat head are both wired here, so they cannot differ.
use crate::*;

/// Pictures and files given by dropping or pasting.
pub fn attachments(app: &App, dir: std::path::PathBuf) {
    let guard = app.as_weak();
    let sink = app.as_weak();
    desktop_drop::bind(
        app.window(),
        move || guard.upgrade().is_some_and(|ui| ui.get_accepts_drop()),
        move |paths| {
            let Some(ui) = sink.upgrade() else { return };
            for path in paths {
                ui.invoke_attach_path(
                    ui.get_selected_id(),
                    path.to_string_lossy().into_owned().into(),
                );
            }
        },
    );
    #[cfg(any(windows, target_os = "macos"))]
    {
        #[cfg(target_os = "macos")]
        use mac_clipboard as clipboard_image;
        #[cfg(windows)]
        use windows_clipboard as clipboard_image;
        let weak = app.as_weak();
        app.on_paste_image(move || {
            let Some(ui) = weak.upgrade() else {
                return false;
            };
            if !ui.get_accepts_drop() {
                return false;
            }
            // Files copied in Explorer or Finder. These may come with a
            // picture of their icon, so they are looked for first.
            let copied = clipboard_image::copied_files();
            if !copied.is_empty() {
                let files: Vec<_> = copied.iter().filter(|path| path.is_file()).collect();
                for path in &files {
                    ui.invoke_attach_path(
                        ui.get_selected_id(),
                        path.to_string_lossy().into_owned().into(),
                    );
                }
                if files.is_empty() {
                    ui.set_attachment_notice("Chưa đính kèm được thư mục".into());
                }
                return true;
            }
            if ui.get_draft_files().row_count() >= 6 {
                ui.set_attachment_notice("Tối đa 6 tệp mỗi tin".into());
                return false;
            }
            match clipboard_image::paste_image(&dir) {
                Ok(None) => return false,
                Ok(Some(path)) => ui.invoke_attach_path(
                    ui.get_selected_id(),
                    path.to_string_lossy().into_owned().into(),
                ),
                Err(e) => ui.set_attachment_notice(e.into()),
            }
            true
        });
    }
}

/// Opening a chat, reading back through it, and answering.
pub fn conversation(app: &App, main: &App) {
    let reading = desktop_reading::Reading::bind(app);
    let paging = std::rc::Rc::new(std::cell::RefCell::new(
        None::<std::sync::mpsc::SyncSender<()>>,
    ));
    let loading_page = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let busy_page = loading_page.clone();
    let trigger = paging.clone();
    let weak_scroll = app.as_weak();
    app.on_chat_scrolled(move |y| {
        if let Some(ui) = weak_scroll.upgrade()
            && ui.get_history_ready()
            && !busy_page.load(std::sync::atomic::Ordering::Acquire)
            && ui.get_history_more()
            && !ui.get_older_error()
            && (!ui.get_follow_end() || ui.get_chat_height() <= ui.get_chat_visible())
            && -y <= (ui.get_chat_visible() * 1.5).max(480.)
            && let Some(tx) = trigger.borrow().as_ref()
        {
            busy_page.store(
                tx.try_send(()).is_ok(),
                std::sync::atomic::Ordering::Release,
            );
        }
    });
    let weak = app.as_weak();
    let selection = Arc::new(std::sync::atomic::AtomicU64::new(0));
    app.on_select_session(move |i| {
        if let Some(a) = weak.upgrade() {
            if let Some(s) = crate::session_list::openable(&a, &i) {
                let restore_before = reading.select(&a, s.id.as_str(), a.get_notice_tail());
                if a.get_media_viewer_visible() {
                    a.invoke_close_media();
                }
                a.set_destination("".into());
                loading_page.store(false, std::sync::atomic::Ordering::Release);
                let loading_page = loading_page.clone();
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                *paging.borrow_mut() = Some(tx);
                a.set_anchor_height(0.);
                a.set_session_readonly(!s.control && !s.reconnecting);
                a.set_selected_title(s.title.clone());
                a.set_selected_id(s.id.clone());
                context_window::clear(&a);
                // On mobile the list is a drawer.  Selecting a row should
                // reveal its chat immediately; otherwise the drawer remains
                // over the conversation and the user must press Back once
                // before seeing the content they just selected.
                if a.get_mobile_layout() {
                    a.set_sidebar_collapsed(true);
                }
                read_state::forget(s.id.as_str());
                a.set_history_ready(false);
                a.set_history_error(false);
                a.set_older_error(false);
                a.set_history_more(false);
                a.invoke_open_draft(s.id.clone());
                if !a.get_session_readonly() {
                    a.invoke_read_settings();
                } else {
                    a.set_picker_visible(false);
                }
                // Fresh/notification opens tail; manual returns restore this
                // chat's stable message anchor after its paged range reloads.
                a.set_messages(ModelRc::default());
                a.set_connection_status("Đang đọc lịch sử…".into());
                let selected_id = s.id.to_string();
                let weak_done = a.as_weak();
                let generation = selection.clone();
                let ticket = generation.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1;
                let reading_ui = reading.clone();
                thread::spawn(move || {
                    let Some(mut reader) = data::Rollout::open(&selected_id) else {
                        let _ = slint::invoke_from_event_loop(move || {
                            if generation.load(std::sync::atomic::Ordering::Acquire) == ticket
                                && let Some(ui) = weak_done.upgrade()
                                && ui.get_selected_id() == selected_id
                            {
                                ui.set_history_error(true);
                                ui.set_connection_status("Không mở được lịch sử".into());
                            }
                        });
                        return;
                    };
                    let Ok(mut before) = reader.tail_boundary() else {
                        let _ = slint::invoke_from_event_loop(move || {
                            if generation.load(std::sync::atomic::Ordering::Acquire) == ticket
                                && let Some(ui) = weak_done.upgrade()
                                && ui.get_selected_id() == selected_id
                            {
                                ui.set_history_error(true);
                                ui.set_connection_status("Không đọc được lịch sử".into());
                            }
                        });
                        return;
                    };
                    let mut first = true;
                    let mut edge = None;
                    while generation.load(std::sync::atomic::Ordering::Acquire) == ticket {
                        let prepend = !first
                            && match rx.recv_timeout(std::time::Duration::from_millis(950)) {
                                Ok(()) => before > 0,
                                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                                Err(_) => false,
                            };
                        if !first
                            && let Some(mut now) = reader.moved()
                            && let Ok(end) = now.tail_boundary()
                        {
                            (reader, before, first, edge) = (now, end, true, None);
                            let (view, current) = (weak_done.clone(), generation.clone());
                            let _ = slint::invoke_from_event_loop(move || {
                                if current.load(std::sync::atomic::Ordering::Acquire) == ticket
                                    && let Some(ui) = view.upgrade()
                                {
                                    ui.set_messages(ModelRc::default());
                                }
                            });
                        }
                        let read_evidence = match reader.followed() {
                            Some(path) => read_state::evidence_of(&selected_id, path),
                            None => read_state::evidence(&selected_id),
                        };
                        let rows = if first || prepend {
                            // Only commit a page boundary after the entire read succeeds.
                            let mut next = before;
                            let page = reader.earlier(&mut next).and_then(|rows| {
                                let mut pages = vec![rows];
                                if first && let Some(target) = restore_before {
                                    while next > target {
                                        if generation.load(std::sync::atomic::Ordering::Acquire)
                                            != ticket
                                        {
                                            return Err(std::io::Error::new(
                                                std::io::ErrorKind::Interrupted,
                                                "chat selection changed",
                                            ));
                                        }
                                        pages.push(reader.earlier(&mut next)?);
                                    }
                                }
                                Ok(pages.into_iter().rev().flatten().collect::<Vec<_>>())
                            });
                            match page {
                                Ok(rows) => {
                                    before = next;
                                    rows
                                }
                                Err(_) if prepend => {
                                    let view = weak_done.clone();
                                    let current = generation.clone();
                                    let busy = loading_page.clone();
                                    let _ = slint::invoke_from_event_loop(move || {
                                        if current.load(std::sync::atomic::Ordering::Acquire)
                                            == ticket
                                            && let Some(ui) = view.upgrade()
                                        {
                                            busy.store(false, std::sync::atomic::Ordering::Release);
                                            ui.set_history_more(false);
                                            ui.set_older_error(true);
                                        }
                                    });
                                    continue;
                                }
                                Err(_) => {
                                    let _ = slint::invoke_from_event_loop(move || {
                                        if generation.load(std::sync::atomic::Ordering::Acquire)
                                            == ticket
                                            && let Some(ui) = weak_done.upgrade()
                                            && ui.get_selected_id() == selected_id
                                        {
                                            ui.set_history_error(true);
                                            ui.set_connection_status(
                                                "Không đọc được trang lịch sử".into(),
                                            );
                                        }
                                    });
                                    break;
                                }
                            }
                        } else {
                            reader.next_batch()
                        };
                        let latest = reader.edge();
                        if !first && latest != edge {
                            wake_list();
                        }
                        edge = latest;
                        if !first && rows.is_empty() && !prepend {
                            loading_page.store(false, std::sync::atomic::Ordering::Release);
                            // A revision can advance between the previous marker
                            // and its parsed page, even without a new display row.
                            let weak = weak_done.clone();
                            let selected = selected_id.clone();
                            let current = generation.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if current.load(std::sync::atomic::Ordering::Acquire) == ticket
                                    && let Some(ui) = weak.upgrade()
                                    && ui.get_selected_id() == selected
                                {
                                    read_state::loaded(&selected, read_evidence);
                                }
                            });
                            continue;
                        }
                        let loading_page = loading_page.clone();
                        let reading_ui = reading_ui.clone();
                        let loaded_before = before;
                        let more = before > 0;
                        let weak_done = weak_done.clone();
                        let generation = generation.clone();
                        let selected_id = selected_id.clone();
                        let initial = first;
                        first = false;
                        let rows = rows
                            .into_iter()
                            .map(|(a, b, c, d)| {
                                let paths = display::apk_paths(&a, &b, &c);
                                // Keep disk access off the event loop, including during pagination.
                                let summaries = paths
                                    .iter()
                                    .take(12)
                                    .map(|path| crate::transport::document_summary(path))
                                    .collect::<Vec<_>>();
                                let (formatted, parts) = if c.starts_with("action") {
                                    (b, Vec::new())
                                } else {
                                    display::prepare_body(&a, &b)
                                };
                                #[cfg(any(windows, target_os = "macos"))]
                                let attachments = desktop_media::resolve(&selected_id, &a, &c, &d);
                                #[cfg(not(any(windows, target_os = "macos")))]
                                let attachments = ();
                                (
                                    (a, formatted, c, d, String::new()),
                                    attachments,
                                    parts,
                                    (paths, summaries),
                                )
                            })
                            .collect::<Vec<_>>();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak_done.upgrade() {
                                if ui.get_selected_id().as_str() == selected_id {
                                    if generation.load(std::sync::atomic::Ordering::Acquire)
                                        != ticket
                                    {
                                        return;
                                    }
                                    if prepend || initial {
                                        reading_ui.loaded(loaded_before);
                                        ui.set_history_more(more);
                                    }
                                    let messages = display::grouped(rows.into_iter().map(
                                        |(row, attachments, parts, paths)| {
                                            let mut message = display::formatted_message(row);
                                            display::attach_parts(&mut message, parts);
                                            display::attach_documents(
                                                &mut message,
                                                paths.0,
                                                paths.1,
                                            );
                                            #[cfg(any(windows, target_os = "macos"))]
                                            let message =
                                                desktop_media::attach(&ui, message, attachments);
                                            message
                                        },
                                    ));
                                    if prepend {
                                        loading_page
                                            .store(false, std::sync::atomic::Ordering::Release);
                                        let mut messages = messages;
                                        display::seam(&ui, &mut messages);
                                        reading_ui.before_prepend(&ui, messages.len());
                                        history_model::insert_older(&ui, messages);
                                        reading_ui.model_changed(&ui);
                                        return;
                                    }
                                    read_state::loaded(&selected_id, read_evidence);
                                    if !initial {
                                        let model = ui.get_messages();
                                        let mut added = 0;
                                        for m in messages {
                                            added += i32::from(display::arrive(&model, m));
                                        }
                                        composer::settle(&ui);
                                        ui.global::<Motion>().set_appending(added);
                                        reading_ui.model_changed(&ui);
                                        return;
                                    }
                                    ui.set_messages(history_model::new(messages));
                                    composer::stand_again(&ui);
                                    ui.set_history_ready(true);
                                    reading_ui.model_changed(&ui);
                                    ui.set_connection_status(
                                        if more {
                                            "Đã kết nối"
                                        } else {
                                            "Đã tải toàn bộ lịch sử"
                                        }
                                        .into(),
                                    );
                                }
                            }
                        });
                    }
                });
            }
        }
    });
    let weak = app.as_weak();
    app.on_choose_file(move |photos| {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui.get_selected_id();
        if id.is_empty() || ui.get_choosing_file() {
            return;
        }
        ui.set_choosing_file(true);
        let weak = weak.clone();
        thread::spawn(move || {
            let dialog = rfd::FileDialog::new();
            let dialog = if photos {
                dialog.set_title("Đính kèm ảnh hoặc video").add_filter(
                    "Ảnh và video",
                    &[
                        "png", "jpg", "jpeg", "webp", "gif", "bmp", "heic", "avif", "mp4", "m4v",
                        "mov", "webm", "mkv", "avi",
                    ],
                )
            } else {
                dialog.set_title("Đính kèm tệp")
            };
            let files = dialog.pick_files().unwrap_or_default();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = weak.upgrade() else { return };
                ui.set_choosing_file(false);
                for path in files {
                    if let Some(value) = path.to_str() {
                        ui.invoke_attach_path(id.clone(), value.into());
                    }
                }
            });
        });
    });
    let weak = app.as_weak();
    let main_done = main.as_weak();
    let restore_here = app.as_weak();
    let restore_main = main.as_weak();
    app.on_restore_send(move |id, operation| {
        let (id, operation) = (id.to_string(), operation.to_string());
        let here = restore_here.clone();
        let main = restore_main.clone();
        thread::spawn(move || {
            // Never replay a draft on startup. The relay can recover an
            // authenticated ACK even when the original UI lost the reply.
            let status = transport::message_receipt(&id, &operation).ok().flatten();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = here.upgrade().or_else(|| main.upgrade()) {
                    composer::restored(&ui, id, operation, status.as_deref());
                }
            });
        });
    });
    app.on_send_message(move |text| {
        let text = text.trim().to_owned();
        let Some(a) = weak.upgrade() else {
            return;
        };
        let thread = a.get_selected_id().to_string();
        if thread.is_empty() {
            a.set_connection_status("Chưa chọn phiên".into());
            return;
        }
        let Some(session) = a
            .get_sessions()
            .iter()
            .find(|session| session.id == thread.as_str())
        else {
            return;
        };
        if !session.control && !session.reconnecting {
            return;
        }
        let kind = session.kind.to_string();
        let main_done = main_done.clone();
        let text = composer::wire_text(&a, &text);
        if !a.invoke_begin_send(thread.clone().into(), text.clone().into()) {
            return;
        }
        let files = a
            .get_draft_files()
            .iter()
            .map(|f| std::path::PathBuf::from(f.path.as_str()))
            .collect::<Vec<_>>();
        let weak_done = a.as_weak();
        let message = a.get_outgoing_operation().to_string();
        let behind_deferred = a.invoke_has_deferred_send(thread.clone().into());
        thread::spawn(move || {
            #[cfg(any(windows, target_os = "macos"))]
            if !files.is_empty() {
                desktop_media::remember(&thread, &files);
            }
            let result =
                transport::send_composed(&thread, &message, &text, &files, &kind, behind_deferred);
            let _ = slint::invoke_from_event_loop(move || {
                // The floating chat can close while a send is in flight. Its
                // drafts and operation still belong to the main window.
                if let Some(ui) = weak_done.upgrade().or_else(|| main_done.upgrade()) {
                    match result {
                        Ok(Some(seal)) => {
                            ui.invoke_defer_unwritten(thread.into(), message.into(), seal.into())
                        }
                        other => ui.invoke_finish_send(
                            thread.into(),
                            message.into(),
                            other.err().unwrap_or_default().into(),
                        ),
                    }
                }
            });
        });
    });
}

/// Marks a chat read once it has been in front of the person.
pub fn reading(app: &App) -> slint::Timer {
    let (read_ui, read_ack_ui) = (app.as_weak(), app.as_weak());
    read_state::bind(
        app,
        move || {
            read_ui
                .upgrade()
                .is_some_and(|ui| read_state::foreground(&ui))
        },
        move |id, evidence| {
            let weak = read_ack_ui.clone();
            thread::spawn(move || {
                if read_state::acknowledge(&id, &evidence) {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak.upgrade() {
                            read_state::acknowledged(&ui, &id, evidence);
                        }
                    });
                }
            });
        },
    )
}

/// The small window beside the floating heads. It writes to the same drafts
/// and the same queue as the main one.
pub fn small(
    main: &App,
    root: &std::path::Path,
    drafts: &composer::Writer,
    outbox: &transport::outbox::Outbox,
) -> Option<heads::Panel> {
    let app = App::new().ok()?;
    app.set_panel(true);
    app.set_mobile_layout(true);
    app.set_paired(true);
    app.set_session_readonly(true);
    app.set_connection_status("Đã kết nối".into());
    avatar::join(&app);
    avatar::desktop_picker(&app);
    apk_client::bind(&app);
    inspector::bind(&app, |body| Ok(transport::inspect(body)));
    composer::join(&app, drafts);
    transport::outbox::join(&app, outbox, drafts.after_enqueue());
    cards::bind(&app, cards::local);
    history_find::bind(&app, |request| Ok(transport::search_history(request)));
    attachments(&app, root.join("native-drafts").join("screenshots"));
    session_list::bind_views(&app, root.join("session-views.json"));
    let clock = session_list::bind(&app);
    menus::bind(&app);
    let read = reading(&app);
    let weak = app.as_weak();
    app.on_switch_view(move |_| {
        if let Some(app) = weak.upgrade() {
            app.set_current_view("sessions".into());
        }
    });
    questions::bind(&app, |body| Ok(transport::answer(&body)));
    picker::bind(&app, |body| Ok(transport::answer(body)));
    chats::bind(&app, |body| Ok(transport::answer(body)));
    let context = context_window::bind(&app, |body| Ok(transport::answer(body)));
    conversation(&app, main);
    #[cfg(any(windows, target_os = "macos"))]
    desktop_media::bind(&app);
    slash::bind(&app);
    crate::selection::bind(&app);
    tool_details::bind(
        &app,
        false,
        std::sync::Arc::new(data::action_detail::read),
        std::sync::Arc::new(desktop_media::detail_picture),
    );
    let main = main.as_weak();
    app.on_open_in_app(move |id| {
        if let Some(main) = main.upgrade() {
            activate_notice(&main, id.into());
            main.invoke_fold_heads();
        }
    });
    Some(heads::Panel {
        app,
        keep: Box::new((clock, read, context)),
    })
}
