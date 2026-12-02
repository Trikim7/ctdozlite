//! Zalo client in Rust — complete TUI & GUI.
//!
//! Protocol reimplemented from Zalo PC 26.10.11.

#![allow(dead_code)]

mod account_storage;
mod attachment_events;
mod document_preview;
mod mute;
mod read_sync;
mod audio;
mod call;
mod chat;
mod crypto;
mod endpoints;
mod gui;
mod logger;
mod login;
mod media;
mod param_cipher;
mod qr;
mod session;
mod secure_session;
mod storage;
mod history_crypto;
mod input_method;
mod sync_history;
mod socket;
mod store;
mod tui;
mod ui;
mod voip_log;

use anyhow::Result;
use session::Session;

pub const POLL_SECS: u64 = 4;

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("ctdozlite v{} (zalo-rust)", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let data_dir = storage::init_data_directory()?;
    eprintln!("Dữ liệu ứng dụng: {}", data_dir.display());
    let dev_mode = args.iter().any(|a| a == "--dev" || a == "-v" || a == "--verbose");
    let dump = args.iter().any(|a| a == "-d" || a == "--dump");
    let dump_raw = args.iter().any(|a| a == "--dump-raw");
    let force_tui = args.iter().any(|a| a == "--tui");
    let force_gui = args.iter().any(|a| a == "--gui");
    let force_qr = args.iter().any(|a| a == "--qr");
    let force_logout = args.iter().any(|a| a == "--logout");

        use fs2::FileExt;
        let mut options=std::fs::OpenOptions::new();options.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)] {use std::os::unix::fs::OpenOptionsExt;options.mode(0o600);}
        let _instance=options.open(account_storage::root()?.join("gui-instance.lock"))?;
        let mut attempts=0;
        loop {
            match _instance.try_lock_exclusive() {
                Ok(())=>break,
                Err(error) if error.kind()==std::io::ErrorKind::WouldBlock && args.iter().any(|a|a=="--restart-wait") && attempts<200=>{
                    attempts+=1;std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(error) if error.kind()==std::io::ErrorKind::WouldBlock=>{
                    let _=storage::atomic_write(std::path::Path::new("activate.request"),b"activate");return Ok(());
                }
                Err(error)=>return Err(error.into()),
            }
        }

    if force_logout {
        account_storage::finish_logout()?;
        println!("Đã đăng xuất khỏi máy này. Lịch sử mã hóa được giữ lại.");
        if !force_gui && !force_tui && !force_qr {
            return Ok(());
        }
    }

    logger::init(dev_mode);

    if dev_mode {
        println!("🔧 [DEV MODE ACTIVATED] – Quét log, chẩn đoán giao thức và trace chi tiết được bật.");
    } else {
        println!("🔒 [PRODUCTION MODE] – Toàn bộ nhật ký và dev inspector được ẩn.");
    }

    let mut s = Session::new(dev_mode, dump, dump_raw)?;

    // Attempt to restore persistent session from disk
    let session_restored = if !force_logout {
        if let Ok(_) = s.load_from_file("session.json") {
            if let Some(li) = &s.login {
                let name = if li.display_name.is_empty() { "Zalo User" } else { &li.display_name };
                println!("✓ Đã khôi phục phiên từ session.json: {name} (UIN: {})", li.uin);
                true
            } else {
                false
            }
        } else {
            false
        }
    } else {
        false
    };

    if session_restored {account_storage::bind_restored(&s.login.as_ref().unwrap().uin)?;}

    // Determine launch mode:
    // If `--gui` is specified (or default when not `--tui` / `--qr` / `--phone`):
    // Open the native GUI window IMMEDIATELY without blocking on network requests!
    // Background worker in `gui.rs` handles `get_server_info`, `get_friends`, and `poll_new_messages`.
    if force_gui || (!force_tui && !force_qr && !args.iter().any(|a| a.starts_with("--phone"))) {
        println!("🚀 Đang khởi chạy giao diện đồ họa Zalo GUI (egui)…");
        #[cfg(target_os = "windows")]
        if !dev_mode {
            #[link(name = "kernel32")]
            extern "system" {
                fn GetConsoleWindow() -> *mut std::ffi::c_void;
            }
            #[link(name = "user32")]
            extern "system" {
                fn ShowWindow(hwnd: *mut std::ffi::c_void, n_cmd_show: i32) -> i32;
            }
            unsafe {
                let hwnd = GetConsoleWindow();
                if !hwnd.is_null() {
                    ShowWindow(hwnd, 0); // SW_HIDE
                }
            }
        }
        let mut viewport = eframe::egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_inner_size([1020.0, 700.0])
            .with_min_inner_size([480.0, 360.0])
            .with_title("Zalo");
        if let Some(icon) = gui::load_app_icon() {
            viewport = viewport.with_icon(std::sync::Arc::new(icon));
        }
        let native_options = eframe::NativeOptions {
            viewport,
            ..Default::default()
        };

        // The GUI hydrates SQLite once; do not load and merge a second full encrypted cache.
        let initial_threads = if session_restored { chat::load_threads_cache() } else { Vec::new() };

        let app_session = s;
        let sync_phone=args.iter().any(|arg|arg=="--sync-phone");
        let result=eframe::run_native(
            "Zalo - Rust Native Client",
            native_options,
            Box::new(move |cc| {
                let mut app=gui::ZaloGuiApp::new(cc, app_session, dev_mode, initial_threads);
                if sync_phone {app.prefer_phone_sync_once();}
                Ok(Box::new(app))
            }),
        )
        .map_err(|e| anyhow::anyhow!("Không thể khởi chạy GUI: {e}"));
        result?;
        if account_storage::forgetting(){account_storage::finish_logout()?;}
        if account_storage::restarting() {
            if account_storage::logging_out(){account_storage::finish_logout()?;}
            // The successor waits for this process to exit and release the global instance lock.
            std::process::Command::new(std::env::current_exe()?).args(["--gui","--restart-wait"]).spawn()?;
            std::process::exit(0);
        }
        return Ok(());
    }

    // 1. Initial server info check for TUI mode
    if let Ok(resp) = login::get_server_info(&s).await {
        if let Some(d) = resp.get("data") {
            s.apply_server_info(d);
        }
        if dev_mode {
            println!("✓ getServerInfo: chat {} • convers {}", s.domains.chat, s.domains.conversation);
        }
    }

    // Otherwise, run in TUI mode:
    println!("🖥️ Khởi chạy chế độ dòng lệnh TUI…");

    // Validate session on server to avoid getting stuck in an expired session
    let session_restored = if session_restored {
        if s.validate_session().await {
            true
        } else {
            println!("⚠️ Phiên đăng nhập trong session.json đã hết hạn. Đang chuyển sang đăng nhập mới…");
            let _ = std::fs::remove_file("session.json");
            s.logout();
            false
        }
    } else {
        false
    };

    // Login via QR or credentials if not already restored
    if force_qr || !session_restored {
        if force_qr {
            println!("… Đang tạo mã QR");
            let _ = qr::login_via_qr(&mut s, "vi").await?;
        } else {
            let arg_val = |name: &str| -> Option<String> {
                args.iter()
                    .position(|a| a == name)
                    .and_then(|i| args.get(i + 1))
                    .cloned()
            };

            let phone = match arg_val("--phone") {
                Some(v) => v,
                None => ui::prompt("Số điện thoại: ")?,
            };
            let password = match arg_val("--pass") {
                Some(v) => v,
                None => ui::prompt_password("Mật khẩu: ")?,
            };
            let iso = match arg_val("--iso") {
                Some(v) => v,
                None => ui::prompt_default("Mã quốc gia", "VN")?,
            };

            if !phone.trim().is_empty() && !password.is_empty() {
                println!("… Đang đăng nhập mật khẩu");
                let v1 = args.iter().any(|a| a == "--v1");
                let _ = if v1 {
                    login::login_by_password_v1(&mut s, phone.trim(), &password).await?
                } else {
                    login::login_by_password(&mut s, phone.trim(), &password, iso.trim()).await?
                };
            }
        }
    }

    if let Some(login)=s.login.as_ref(){account_storage::bind_restored(&login.uin)?;}

    // Fetch initial threads and hydrate with local SQLite history
    let mut initial_threads = chat::load_threads_cache();
    store::load_history_into_threads("zalo_history.db", &mut initial_threads, 200);
    if s.login.is_some() {
        match chat::get_friends(&s).await {
            Ok(list) => {
                for ft in list {
                    if let Some(ex) = initial_threads.iter_mut().find(|t| t.id == ft.id) {
                        if !ft.name.is_empty() {
                            ex.name = ft.name;
                        }
                        ex.is_group = ex.is_group || ft.is_group;
                    } else {
                        initial_threads.push(ft);
                    }
                }
                let mut poll_state = chat::PollState::default();
                if let Err(e) = chat::poll_new_messages(&s, &mut poll_state, &mut initial_threads).await {
                    crate::logger::log_error("main::poll_new_messages", &e.to_string());
                    eprintln!("! Lỗi tải tin nhắn gần nhất: {e}");
                }
            }
            Err(e) => {
                crate::logger::log_error("main::get_friends", &e.to_string());
                eprintln!("! Lỗi tải danh sách bạn bè: {e}");
            }
        }
    }

    let tui_app = tui::TuiApp::new(&mut s, initial_threads);
    tui::run_tui(tui_app).await?;

    Ok(())
}

mod inline_video;

mod phone_sync;
mod phone_sync_v1;

pub mod avatar;
pub mod call_support;

pub mod clipboard;

pub mod nicknames;
