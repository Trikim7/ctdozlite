//! Complete native desktop GUI powered by `eframe` and `egui`.
//!
//! Designed with the UI/UX Pro Max Minimalism & Swiss Style system:
//! - Zero-idle-CPU reactive architecture (event-driven repaint, zero per-frame Thread cloning)
//! - Custom vector icons rendered via `egui::Painter` (zero texture/SVG bloat)
//! - High-contrast Light & Dark semantic color tokens (`#0068FF` / `#2563EB` primary, `#059669` online accent)
//! - Filterable conversation sidebar (`Tất cả`, `Cá nhân`, `Nhóm`), avatar badges, and grouped chat bubbles
//! - Built-in Zalo Sticker rendering & picker (`[Nhãn dán]`)

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

use eframe::egui::{
    self, Align, Color32, CursorIcon, FontId, Id, Key, Layout, Margin, Pos2, Rect, RichText,
    Rounding, Sense, Stroke, TextureHandle, TextureOptions, Vec2,
};

use crate::chat::{ChatMessage, Thread};
use crate::logger::{self, FindingLevel, LogEntry, ScanFinding};
use crate::qr::QrLogin;
use crate::session::Session;


pub(crate) fn image_slots() -> &'static std::sync::Arc<tokio::sync::Semaphore> {
    static SLOTS: std::sync::OnceLock<std::sync::Arc<tokio::sync::Semaphore>>=std::sync::OnceLock::new();
    SLOTS.get_or_init(||std::sync::Arc::new(tokio::sync::Semaphore::new(3)))
}

mod memory;
use memory::{TextureCache, media_visible};
mod messages;
mod modals;
mod settings;
use settings::settings_geometry;
mod stickers;
mod theme;
mod worker;
mod workspace;

pub use theme::{emoji_to_tex_key, load_app_icon, lucide, REACTION_LIST};
pub use worker::WorkerCmd;
use messages::*;
use stickers::*;
use theme::*;
use worker::*;

pub enum GuiEvent {
    StickerPackFailed{cate_id:u64},
    AttachmentBatchDone,
    SeenResult{owner:String,id:String,msg:String,ok:bool},
    MuteSnapshot{owner:String,result:Result<HashMap<String,i64>,String>,requested:bool},
    DocumentReady{id:u64,result:Result<crate::document_preview::Preview,String>},
    QrReady {
        qr_login: QrLogin,
        qr_image: egui::ColorImage,
    },
    QrScanned {
        name: String,
    },
    LoginSuccess {
        name: String,
        uin: String,
        avatar: Option<String>,
    },
    LoginFailed(String),
    ThreadsUpdated(Vec<Thread>),
    HistoryUpdated(Vec<Thread>),
    HistoryStatus(String),
    HistoryFinished(String),
    MessageSent {
        thread_id: String,
        text: String,
        msg_id: String,
    },
    StickerSent {
        thread_id: String,
        msg_id: String,
        sticker_id: u64,
        cate_id: u64,
        sticker_type: u32,
    },
    AttachmentUploading,
    AttachmentBatchFailed { thread_id: String, caption: String, files: Vec<crate::clipboard::Attachment> },
    PickedAttachments { thread_id: String, files: Vec<std::path::PathBuf> },
    AttachmentSent {
        thread_id: String,
        msg: ChatMessage,
    },
    StickerImageReady {
        key: String,
        image: egui::ColorImage,
        _permit: tokio::sync::OwnedSemaphorePermit,
    },
    AliasesUpdated {owner:String,result:Result<HashMap<String,String>,String>},
    ClipboardReady {thread_id:String,result:Result<crate::clipboard::Contents,String>},
    CallSupportReady(crate::call_support::CallSupport),
    InlineVideoReady {url:String,path:tempfile::TempPath},
    InlineVideoFailed {url:String},
    ImageFailed {key:String},
    StickerStoreLoaded(Vec<crate::chat::StickerPackInfo>),
    StickerPackItemsLoaded {
        cate_id: u64,
        name: String,
        items: Vec<crate::chat::StickerItem>,
    },
    StickerSearchResults {
        keyword: String,
        items: Vec<crate::chat::StickerItem>,
    },
    StickerSuggestKeywordsLoaded(Vec<String>),
    ComposerStickerSuggestions {
        keyword: String,
        items: Vec<crate::chat::StickerItem>,
    },
    LinkPreviewReady(crate::chat::LinkMetadata),
    PhoneLookupSuccess(crate::chat::PhoneLookupResult),
    PhoneLookupFailed(String),
    FriendStatusChecked {
        user_id: String,
        status: crate::chat::FriendshipStatus,
    },
    QuoteSent {
        thread_id: String,
        text: String,
        msg_id: String,
        quoted: ChatMessage,
    },
    Reacted {
        thread_id: String,
        msg_id: String,
        ts: i64,
        reaction: String,
    },
    MessageDeleted {
        thread_id: String,
        msg_id: String,
        ts: i64,
    },
    MessageRecalled {
        thread_id: String,
        msg_id: String,
        ts: i64,
    },
    SendFailed {
        thread_id: String,
        text: String,
        error: String,
    },
    SessionExpired(String),
    CallStateChanged(String),
    IncomingCall {
        call_id: i64,
        caller_id: String,
        caller_name: String,
        is_video: bool,
        is_group: bool,
    },
    CallRejected {
        code: i64,
        reason: String,
    },
    StatusUpdate(String),
    LoggedOut,
    RestartForLogin,
}

#[derive(Debug, Clone)]
struct ActiveCallOverlay {
    partner_id: String,
    partner_name: String,
    is_video: bool,
    is_group: bool,
    state_label: String,
    started_at: std::time::Instant,
    mic_muted: bool,
    cam_enabled: bool,
    is_incoming_ringing: bool,
    error_code: Option<i64>,
    error_reason: Option<String>,
}

#[derive(Debug, Clone)]
struct ImageViewerModal {
    tex_key: String,
    hd_tex_key: Option<String>,
    full_url: String,
    title: String,
    sender: String,
    time: String,
    zoom: f32,
    pan: Vec2,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    Privacy,
    Sync,
    Appearance,
    Notifications,
    Messages,
    Utilities,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct AppSettings {
    // 1. Cài đặt chung
    show_all_contacts: bool,
    language: String,
    autostart_on_boot: bool,
    remember_login: bool,
    download_dir: String,
    // 2. Quyền riêng tư
    show_birthday: String,
    show_online_status: bool,
    show_seen_status: bool,
    allow_message_from: String,
    allow_call_from: String,
    allow_search_by_phone: bool,
    friend_src_qr: bool,
    friend_src_group: bool,
    friend_src_card: bool,
    // 3. Giao diện
    theme_mode: String, // "light" | "dark" | "system"
    use_avatar_as_wallpaper: bool,
    // 4. Thông báo
    enable_notifications: bool,
    muted_threads: HashSet<String>,
    read_points: HashMap<String,HashMap<String,i64>>,
    server_seen_ids:HashMap<String,HashMap<String,String>>,
    server_mutes: HashMap<String,HashMap<String,i64>>,
    play_notification_sound: bool,
    // 5. Tin nhắn
    quick_messages_enabled: bool,
    hidden_chat_pin_enabled: bool,
    split_priority_inbox: bool,
    excel_paste_mode: String, // "image" | "text" | "ask"
    double_click_to_reply: bool,
    show_typing_indicator: bool,
    // 6. Tiện ích
    suggest_stickers_while_typing: bool,
    suggest_mentions: bool,
    enable_gif_search: bool,
    enable_sticker_keyword_search: bool,
    // 7. Thiết bị cuộc gọi (Mic & Camera)
    selected_mic_device: String,
    selected_output_device: String,
    selected_camera_device: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        let default_dl = std::env::var("USERPROFILE")
            .ok()
            .map(|p| format!(r"{p}\Downloads\Zalo Received Files"))
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|h| format!("{h}/Downloads/Zalo Received Files"))
            })
            .unwrap_or_else(|| "Downloads/Zalo Received Files".into());
        Self {
            show_all_contacts: false,
            language: "Tiếng Việt".into(),
            autostart_on_boot: true,
            remember_login: true,
            download_dir: default_dl,
            show_birthday: "Không hiện".into(),
            show_online_status: true,
            show_seen_status: true,
            allow_message_from: "Tất cả mọi người".into(),
            allow_call_from: "Bạn bè và người lạ từng liên hệ".into(),
            allow_search_by_phone: true,
            friend_src_qr: true,
            friend_src_group: true,
            friend_src_card: true,
            theme_mode: "dark".into(),
            use_avatar_as_wallpaper: false,
            enable_notifications: true,
            muted_threads: HashSet::new(),
            read_points:HashMap::new(),
            server_seen_ids:HashMap::new(),
            server_mutes:HashMap::new(),
            play_notification_sound: false,
            quick_messages_enabled: true,
            hidden_chat_pin_enabled: true,
            split_priority_inbox: false,
            excel_paste_mode: "ask".into(),
            double_click_to_reply: true,
            show_typing_indicator: true,
            suggest_stickers_while_typing: true,
            suggest_mentions: true,
            enable_gif_search: true,
            enable_sticker_keyword_search: true,
            selected_mic_device: String::new(),
            selected_output_device: String::new(),
            selected_camera_device: String::new(),
        }
    }
}

impl AppSettings {
    fn muted(&self,owner:&str,id:&str,is_group:bool)->bool {
        self.server_mutes.get(owner).map(|m|m.get(&crate::mute::key(id,is_group)).is_some_and(|t|*t<0||*t>crate::login::unix_now())).unwrap_or_else(||self.muted_threads.contains(id))
    }
    fn load() -> Self {
        std::fs::read_to_string("app_settings.json")
            .ok()
            .and_then(|s| serde_json::from_str::<Self>(&s).ok())
            .unwrap_or_default()
    }

    fn save(&self) {
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = crate::storage::atomic_write(std::path::Path::new("app_settings.json"), json.as_bytes());
        }
    }
}


pub struct ZaloGuiApp {
    chat_view_anchor:Option<(String,String,f32)>,
    chat_at_bottom:bool,
    chat_previous_count:(String,usize),
    staged_temps:HashMap<std::path::PathBuf,std::sync::Arc<tempfile::TempPath>>,
    attachment_sending:bool,
    seen_requests:HashMap<String,(String,std::time::Instant,bool)>,
    document_id:u64,
    document_preview:Option<(String,Option<Result<crate::document_preview::Preview,String>>)>,
    persistence_dirty: std::cell::Cell<bool>,
    // Theme state
    dark_mode: bool,
    theme_dirty: bool,

    // Session state
    is_logged_in: bool,
    nicknames: HashMap<String,String>,
    alias_sync_pending: bool,
    last_alias_sync: std::time::Instant,
    user_name: String,
    user_uin: String,
    user_avatar: Option<String>,

    // Login screen state
    login_tab: LoginTab,
    phone_input: String,
    password_input: String,
    login_in_progress: bool,
    login_status_msg: String,

    // QR state
    qr_texture: Option<TextureHandle>,
    qr_status: String,

    // Chat screen state
    threads: Vec<Thread>,
    selected_thread_index: usize,
    chat_render_window: (String, usize),
    chat_scroll_anchor: Option<String>,
    sidebar_revision: u64,
    sidebar_cache: Option<(u64, String, ThreadFilter, Vec<usize>)>,
    thread_filter: ThreadFilter,
    search_query: String,
    input_message: String,
    ime_state: crate::input_method::ImeState,
    history_sync_started: bool,
    phone_sync_on_start: bool,
    history_status: String,
    history_sync_active: bool,
    status_msg: String,

    // Reply / forward state
    replying_to: Option<ChatMessage>,
    forward_msg: Option<ChatMessage>,
    forward_filter: String,
    filter_starred_only: bool,
    active_call: Option<ActiveCallOverlay>,
    image_viewer: Option<ImageViewerModal>,
    inline_video: Option<crate::inline_video::InlineVideo>,
    video_loading_url: Option<String>,

    info_drawer_open: bool,
    profile_menu_open: bool,
    send_error: Option<String>,
    failed_attachments: Option<(String, String, Vec<crate::clipboard::Attachment>)>,
    toast_notice: Option<(String, std::time::Instant)>,
    phone_modal_open: bool,
    phone_modal_input: String,
    phone_lookup_loading: bool,
    phone_lookup_result: Option<crate::chat::PhoneLookupResult>,
    phone_lookup_error: Option<String>,
    in_chat_search_open: bool,
    in_chat_search_query: String,
    in_chat_search_focus_pending: bool,
    // Sticker picker & image cache state
    sticker_picker_open: bool,
    sticker_tab: StickerTab,
    sticker_textures: TextureCache,
    loading_stickers: HashSet<String>,
    emoji_textures: HashMap<String, TextureHandle>,
    app_logo_texture: Option<TextureHandle>,
    sticker_store_packs: Vec<crate::chat::StickerPackInfo>,
    sticker_store_loading: bool,
    sticker_store_filter: String,
    sticker_pack_items: HashMap<u64, Vec<crate::chat::StickerItem>>,
    loading_sticker_packs: HashSet<u64>,
    pinned_sticker_packs: Vec<(u64, String)>,
    sticker_search_query: String,
    sticker_search_results: Vec<crate::chat::StickerItem>,
    sticker_search_loading: bool,
    last_sticker_search_dispatched: String,
    last_sticker_search_edit_at: std::time::Instant,
    sticker_suggest_keywords: HashSet<String>,
    composer_sticker_cache: HashMap<String, Vec<crate::chat::StickerItem>>,
    composer_sticker_loading: HashSet<String>,
    dismissed_sticker_suggest_for: String,
    last_composer_text: String,
    last_composer_edit_at: std::time::Instant,
    composer_sticker_selected: Option<usize>,
    composer_focus_pending: bool,
    pending_clipboard_thread: Option<String>,
    clipboard_loading: bool,
    clipboard_temp: Option<std::sync::Arc<tempfile::TempPath>>,
    pending_clipboard_files: Vec<std::path::PathBuf>,
    pending_clipboard_image: Option<(std::path::PathBuf, u32, u32, TextureHandle)>,
    unread_counts: HashMap<String, usize>,
    link_metadata_cache: HashMap<String, crate::chat::LinkMetadata>,
    loading_link_previews: HashSet<String>,
    dismissed_link_preview_for: String,
    friend_status_map: HashMap<String, crate::chat::FriendshipStatus>,
    checking_friend_status: HashSet<String>,
    call_support: Option<crate::call_support::CallSupport>,
    checking_call_support: bool,
    settings_modal_open: bool,
    settings_tab: SettingsTab,
    settings: AppSettings,

    // Dev Inspector state
    dev_mode: bool,
    dev_panel_open: bool,
    dev_tab: DevTab,
    selected_log: Option<LogEntry>,
    scanner_findings: Vec<ScanFinding>,

    // Background channels
    event_rx: Receiver<GuiEvent>,
    #[allow(dead_code)]
    event_tx: Sender<GuiEvent>,

    // Background poll trigger
}

#[derive(Debug, PartialEq, Eq)]
enum LoginTab {
    QrCode,
    Password,
}

#[derive(Debug, PartialEq, Eq)]
enum DevTab {
    Logs,
    Scanner,
    CryptoState,
}

impl ZaloGuiApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        session: Session,
        dev_mode: bool,
        initial_threads: Vec<Thread>,
    ) -> Self {
        setup_custom_fonts(&cc.egui_ctx);
        let mut loaded_settings = AppSettings::load();
        crate::media::set_selected_mic_device(&loaded_settings.selected_mic_device);
        crate::media::set_selected_output_device(&loaded_settings.selected_output_device);
        crate::media::set_selected_camera_device(&loaded_settings.selected_camera_device);
        let dark_mode = loaded_settings.theme_mode != "light";
        if dark_mode {
            ThemePalette::dark().apply_to_ctx(&cc.egui_ctx);
        } else {
            ThemePalette::light().apply_to_ctx(&cc.egui_ctx);
        }

        let (tx, rx) = channel();

        let is_logged_in = session.login.is_some();
        let (user_name, user_uin, user_avatar) = session
            .login
            .as_ref()
            .map(|l| {
                (
                    l.display_name.clone(),
                    l.uin.clone(),
                    if l.avatar.is_empty() {
                        None
                    } else {
                        Some(l.avatar.clone())
                    },
                )
            })
            .unwrap_or_default();

        let mut threads = if !is_logged_in { Vec::new() } else if initial_threads.is_empty() {
            crate::chat::load_threads_cache()
        } else {
            initial_threads
        };
        if let Some(li) = session.login.as_ref() {
            if !li.send2me_id.is_empty() {
                for t in threads.iter_mut() {
                    if !t.is_group && t.name.contains("Cloud của tôi") {
                        t.id = li.send2me_id.clone();
                    }
                }
            }
        }
        crate::chat::deduplicate_threads(&mut threads, None);
        if is_logged_in {
            crate::store::load_history_into_threads("zalo_history.db", &mut threads, 200);
            crate::chat::deduplicate_threads(&mut threads, None);
            crate::chat::save_threads_cache(&threads);
        }

        let selected_thread_index = threads
            .iter()
            .enumerate()
            .max_by_key(|(_, t)| t.messages.last().map(|m| m.ts).unwrap_or(0))
            .map(|(idx, _)| idx)
            .unwrap_or(0);
        let mut unread_counts=HashMap::new();
        if is_logged_in {
            let server_reads=loaded_settings.server_seen_ids.get(&user_uin);
            let points=loaded_settings.read_points.entry(user_uin.clone()).or_default();
            for t in &threads {
                let point=points.entry(t.id.clone()).or_insert_with(||t.messages.iter().map(|m|m.ts).max().unwrap_or(0));
                let count=t.messages.iter().filter(|m|!m.is_outgoing&&crate::read_sync::unread(&m.id,m.ts,*point,server_reads.and_then(|p|p.get(&t.id)))).count();
                if count>0{unread_counts.insert(t.id.clone(),count);}
            }
            loaded_settings.save();
        }

        let app = Self {
            dark_mode,
            theme_dirty: false,
            is_logged_in,
            nicknames: crate::nicknames::load(&user_uin),
            alias_sync_pending:false,
            last_alias_sync:std::time::Instant::now()-Duration::from_secs(301),
            user_name,
            user_uin,
            user_avatar,
            login_tab: LoginTab::QrCode,
            phone_input: String::new(),
            password_input: String::new(),
            login_in_progress: false,
            login_status_msg: String::new(),
            qr_texture: None,
            qr_status: "Đang tạo mã QR đăng nhập…".into(),
            threads,
            selected_thread_index,
            chat_render_window: (String::new(), 150),
            chat_scroll_anchor: None,
            sidebar_revision: 0,
            sidebar_cache: None,
            thread_filter: ThreadFilter::All,
            search_query: String::new(),
            input_message: String::new(),
            ime_state: crate::input_method::ImeState::default(),
            history_sync_started: false,
            phone_sync_on_start: false,
            history_status: String::new(),
            history_sync_active: false,
            replying_to: None,
            forward_msg: None,
            forward_filter: String::new(),
            filter_starred_only: false,
            active_call: None,
            image_viewer: None,
            inline_video: None,
            video_loading_url: None,
            status_msg: "Trực tuyến · Sẵn sàng".into(),
            info_drawer_open: true,
            profile_menu_open: false,
            send_error: None,
            failed_attachments: None,
            toast_notice: None,
            phone_modal_open: false,
            phone_modal_input: String::new(),
            phone_lookup_loading: false,
            phone_lookup_result: None,
            phone_lookup_error: None,
            in_chat_search_open: false,
            in_chat_search_query: String::new(),
            in_chat_search_focus_pending: false,
            sticker_picker_open: false,
            sticker_tab: StickerTab::Popular,
            persistence_dirty: std::cell::Cell::new(false),
            sticker_textures: TextureCache::default(),
            loading_stickers: HashSet::new(),
            emoji_textures: load_default_emoji_textures(&cc.egui_ctx),
            app_logo_texture: load_app_logo_texture(&cc.egui_ctx),
            sticker_store_packs: Vec::new(),
            sticker_store_loading: false,
            sticker_store_filter: String::new(),
            sticker_pack_items: HashMap::new(),
            loading_sticker_packs: HashSet::new(),
            pinned_sticker_packs: FEATURED_PACK_TABS
                .iter()
                .map(|&(cid, title)| (cid, title.to_string()))
                .collect(),
            sticker_search_query: String::new(),
            sticker_search_results: Vec::new(),
            sticker_search_loading: false,
            last_sticker_search_dispatched: String::new(),
            last_sticker_search_edit_at: std::time::Instant::now(),
            sticker_suggest_keywords: HashSet::new(),
            composer_sticker_cache: HashMap::new(),
            composer_sticker_loading: HashSet::new(),
            dismissed_sticker_suggest_for: String::new(),
            last_composer_text: String::new(),
            last_composer_edit_at: std::time::Instant::now(),
            composer_sticker_selected: None,
            composer_focus_pending: false,
            pending_clipboard_thread: None,
            clipboard_loading: false,
            clipboard_temp: None,
            pending_clipboard_files: Vec::new(),
            pending_clipboard_image: None,
            unread_counts,
            document_id:0,
            chat_view_anchor:None,
            chat_at_bottom:true,
            chat_previous_count:(String::new(),0),
            staged_temps:HashMap::new(),
            attachment_sending:false,
            seen_requests:HashMap::new(),
            document_preview:None,
            link_metadata_cache: HashMap::new(),
            loading_link_previews: HashSet::new(),
            dismissed_link_preview_for: String::new(),
            friend_status_map: HashMap::new(),
            checking_friend_status: HashSet::new(),
            call_support: None,
            checking_call_support: false,
            settings_modal_open: false,
            settings_tab: SettingsTab::General,
            settings: loaded_settings,
            dev_mode,
            dev_panel_open: false,
            dev_tab: DevTab::Logs,
            selected_log: None,
            scanner_findings: Vec::new(),
            event_rx: rx,
            event_tx: tx.clone(),
        };

        spawn_session_worker(session, tx, cc.egui_ctx.clone());

        if let Some(wtx) = WORKER_TX.get() {
            if is_logged_in {
                let _ = wtx.send(WorkerCmd::UpdatePollThreads { known_threads: app.poll_thread_metadata() });
                let _ = wtx.send(WorkerCmd::RefreshThreads);
            } else {
                let _ = wtx.send(WorkerCmd::RequestQr);
            }
        }

        app
    }

    fn palette(&self) -> ThemePalette {
        if self.dark_mode {
            ThemePalette::dark()
        } else {
            ThemePalette::light()
        }
    }

    fn thread_display_name<'a>(&'a self,thread:&'a Thread)->&'a str {
        crate::nicknames::display_name(&self.nicknames,thread)
    }

    fn request_clipboard(&mut self,thread_id:&str,fallback:Option<String>) {
        if self.clipboard_loading{return;}
        if let Some(tx)=WORKER_TX.get(){self.clipboard_loading=true;let _=tx.send(WorkerCmd::ReadClipboard {thread_id:thread_id.to_owned(),fallback});}
    }

    fn poll_thread_metadata(&self) -> Vec<(String, String, bool)> {
        self.threads.iter().map(|t|(t.id.clone(),t.name.clone(),t.is_group)).collect()
    }
    fn persist_threads_async(&self) {
        self.persistence_dirty.set(true);
    }

    fn check_events(&mut self, ctx: &egui::Context) {
        if crate::account_storage::restarting(){ctx.send_viewport_cmd(egui::ViewportCommand::Close);return;}
        for index in 0..64 {
            if crate::account_storage::restarting(){ctx.send_viewport_cmd(egui::ViewportCommand::Close);break;}
            let Ok(event)=self.event_rx.try_recv() else{break;};
            if index==63 {ctx.request_repaint();}
            match event {
                GuiEvent::QrReady { qr_image, .. } => {
                    self.qr_texture = Some(ctx.load_texture(
                        "qr_code_tex",
                        qr_image,
                        TextureOptions::NEAREST,
                    ));
                    self.qr_status = "Mở ứng dụng Zalo trên điện thoại và quét mã QR".into();
                    self.login_in_progress = false;
                }
                GuiEvent::QrScanned { name } => {
                    self.qr_status =
                        format!("Đã quét bởi {name} — Vui lòng bấm 'Đăng nhập' trên điện thoại…");
                }
                GuiEvent::LoginSuccess { name, uin, avatar } => {
                    self.history_sync_started=false;
                    self.is_logged_in = true;
                    self.user_name = name;
                    self.nicknames=crate::nicknames::load(&uin);self.alias_sync_pending=false;self.last_alias_sync=std::time::Instant::now()-Duration::from_secs(301);
                    self.sidebar_revision=self.sidebar_revision.wrapping_add(1);
                    self.user_uin = uin;
                    if avatar.is_some() {
                        self.user_avatar = avatar;
                    }
                    self.login_in_progress = false;
                    self.composer_sticker_cache.retain(|_, v| !v.is_empty());
                    self.status_msg = "Trực tuyến · Đồng bộ thời gian thực".into();
                }
                GuiEvent::LoginFailed(err) => {
                    self.login_in_progress = false;
                    self.login_status_msg = format!("Lỗi đăng nhập: {err}");
                    self.qr_status=self.login_status_msg.clone();
                }
                GuiEvent::HistoryStatus(status) => { self.history_status=status; self.history_sync_active=true; }
                GuiEvent::HistoryFinished(status) => { self.history_status=status; self.history_sync_active=false; }
                GuiEvent::HistoryUpdated(updates) => {
                    let selected=self.threads.get(self.selected_thread_index).map(|t|t.id.clone());
                    let mut changed=false;
                    for mut incoming in updates {
                        if incoming.id.is_empty() || incoming.id=="0" {continue;}
                        crate::chat::normalize_thread_times(std::slice::from_mut(&mut incoming));
                        if let Some(existing)=self.threads.iter_mut().find(|t|t.id==incoming.id) {
                            changed |= crate::chat::merge_thread_into(existing,incoming,true);
                        } else { self.threads.push(incoming);changed=true; }
                    }
                    if !changed {continue;}
                    if let Some(id)=selected {
                        if let Some(index)=self.threads.iter().position(|t|t.id==id) {self.selected_thread_index=index;}
                    }
                    // Backfilled messages are old: do not increment unread badges or play notifications.
                    self.sidebar_revision = self.sidebar_revision.wrapping_add(1);
                    if let Some(tx)=WORKER_TX.get(){let _=tx.send(WorkerCmd::UpdatePollThreads { known_threads:self.poll_thread_metadata() });}
                }
                GuiEvent::ThreadsUpdated(updates) => {
                    if self.is_logged_in && !updates.is_empty() {
                        if !self.history_sync_started {
                            self.history_sync_started=true;
                            if let Some(tx)=WORKER_TX.get() {let command=if std::mem::take(&mut self.phone_sync_on_start){WorkerCmd::SyncPhone}else{WorkerCmd::SyncHistory};let _=tx.send(command);}
                        }
                        let active_tid = self
                            .threads
                            .get(self.selected_thread_index)
                            .map(|t| t.id.clone())
                            .unwrap_or_default();
                        let is_focused = ctx.input(|i| i.focused);
                        let mut new_incoming_alert = false;
                        let mut changed = false;

                        let server_reads=self.settings.server_seen_ids.get(&self.user_uin);
                        let server_mutes=self.settings.server_mutes.get(&self.user_uin);
                        let local_mutes=&self.settings.muted_threads;
                        let points=self.settings.read_points.entry(self.user_uin.clone()).or_default();
                        let mut points_changed=false;
                        for nt in updates {
                            if let Some(existing) = self.threads.iter_mut().find(|t| t.id == nt.id)
                            {
                                let point=points.entry(existing.id.clone()).or_insert_with(||{points_changed=true;existing.messages.iter().map(|m|m.ts).max().unwrap_or(0)});
                                let cursor=server_reads.and_then(|r|r.get(&existing.id));
                                let old_count=existing.messages.iter().filter(|m|!m.is_outgoing&&crate::read_sync::unread(&m.id,m.ts,*point,cursor)).count();
                                changed |= crate::chat::merge_thread_into(existing, nt, true);
                                if existing.id==active_tid && is_focused {
                                    let latest=existing.messages.iter().map(|m|m.ts).max().unwrap_or(0);
                                    if latest>*point {*point=latest;points_changed=true;}
                                    self.unread_counts.remove(&existing.id);
                                } else {
                                    let count=existing.messages.iter().filter(|m|!m.is_outgoing&&crate::read_sync::unread(&m.id,m.ts,*point,cursor)).count();
                                    if count>0 {self.unread_counts.insert(existing.id.clone(),count);}else{self.unread_counts.remove(&existing.id);}
                                    let muted=server_mutes.map(|m|m.get(&crate::mute::key(&existing.id,existing.is_group)).is_some_and(|t|*t<0||*t>crate::login::unix_now())).unwrap_or_else(||local_mutes.contains(&existing.id));
                                    if count>old_count && !muted {new_incoming_alert=true;}
                                }
                            } else if !nt.id.is_empty() && nt.id != "0" {
                                let point=points.entry(nt.id.clone()).or_insert_with(||{points_changed=true;nt.messages.iter().map(|m|m.ts).max().unwrap_or(0)});
                                let count=nt.messages.iter().filter(|m|!m.is_outgoing&&crate::read_sync::unread(&m.id,m.ts,*point,server_reads.and_then(|r|r.get(&nt.id)))).count();
                                if count>0 {self.unread_counts.insert(nt.id.clone(),count);}
                                self.threads.push(nt);
                                changed = true;
                            }
                        }
                        if points_changed {self.settings.save();}

                        if new_incoming_alert && self.settings.enable_notifications {
                            let total_unread: usize = self.unread_counts.values().sum();
                            let title = if total_unread > 0 {
                                format!("({total_unread}) Zalo")
                            } else {
                                "Zalo".to_string()
                            };
                            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
                            if !is_focused {
                                ctx.send_viewport_cmd(
                                    egui::ViewportCommand::RequestUserAttention(
                                        egui::UserAttentionType::Informational,
                                    ),
                                );
                            }
                        }
                        if !changed { continue; }
                        if !active_tid.is_empty() {
                            if let Some(idx) = self
                                .threads
                                .iter()
                                .position(|t| t.id == active_tid)
                            {
                                self.selected_thread_index = idx;
                            }
                        }
                        if self.selected_thread_index >= self.threads.len() {
                            self.selected_thread_index = self.threads.len().saturating_sub(1);
                        }
                        self.persist_threads_async();
                    }
                    self.status_msg = format!("Trực tuyến · Cập nhật {}", crate::ui::clock());
                }
                GuiEvent::SessionExpired(reason) => {
                    crate::account_storage::request_logout();ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    self.is_logged_in = false;
                    self.qr_texture = None;
                    self.qr_status = format!(
                        "{reason} — Quét mã QR bên dưới để khôi phục phiên trực tuyến."
                    );
                    self.status_msg = format!("{reason} (Lịch sử tin nhắn vẫn được bảo toàn)");
                }
                GuiEvent::RestartForLogin => {ctx.send_viewport_cmd(egui::ViewportCommand::Close);}
                GuiEvent::LoggedOut => {
                    self.is_logged_in = false;
                    self.user_name.clear();
                    self.user_uin.clear();
                    self.threads.clear();
                    self.sidebar_cache=None;
                    self.sidebar_revision=self.sidebar_revision.wrapping_add(1);
                    self.selected_thread_index = 0;
                    self.qr_texture = None;
                    self.qr_status = "Đang xin mã QR mới…".into();
                    self.status_msg = "Đã đăng xuất".into();
                }
                GuiEvent::MessageSent {
                    thread_id,
                    text,
                    msg_id,
                } => {
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        t.preview = text.clone();
                        let now = crate::ui::clock();
                        t.time = now.clone();
                        let final_id = if msg_id.is_empty() {
                            format!("out_{}", crate::login::unix_now())
                        } else {
                            msg_id
                        };
                        if !t.messages.iter().any(|m| !m.id.is_empty() && m.id == final_id) {
                            t.messages.push(ChatMessage {
                                id: final_id,
                                sender: "Tôi".into(),
                                text,
                                time: now,
                                is_outgoing: true,
                                ts: (crate::login::unix_now() * 1000) as i64,
                                ..Default::default()
                            });
                            t.messages.sort_by_key(|m| m.ts);
                        }
                        self.persist_threads_async();
                    }
                    self.status_msg = format!("Đã gửi tin nhắn lúc {}", crate::ui::clock());
                }
                GuiEvent::StickerSent {
                    thread_id,
                    msg_id,
                    sticker_id,
                    cate_id,
                    sticker_type,
                } => {
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        t.preview = "[Nhãn dán]".into();
                        let now = crate::ui::clock();
                        t.time = now.clone();
                        let final_id = if msg_id.is_empty() {
                            format!("out_{}", crate::login::unix_now())
                        } else {
                            msg_id
                        };
                        if !t.messages.iter().any(|m| !m.id.is_empty() && m.id == final_id) {
                            t.messages.push(ChatMessage {
                                id: final_id,
                                sender: "Tôi".into(),
                                text: "[Nhãn dán]".into(),
                                time: now,
                                is_outgoing: true,
                                ts: (crate::login::unix_now() * 1000) as i64,
                                sticker_id: Some(sticker_id),
                                sticker_cate_id: Some(cate_id),
                                sticker_type: Some(sticker_type),
                                ..Default::default()
                            });
                            t.messages.sort_by_key(|m| m.ts);
                        }
                        self.persist_threads_async();
                    }
                    self.status_msg = format!("Đã gửi nhãn dán lúc {}", crate::ui::clock());
                }
                GuiEvent::AttachmentUploading => {self.attachment_sending=true;self.send_error=None;self.show_toast("Đang tải tệp lên Zalo…");}
                GuiEvent::AttachmentBatchDone=>{self.attachment_sending=false;}
                GuiEvent::AttachmentBatchFailed {thread_id, caption, files} => {
                    self.failed_attachments=Some((thread_id, caption, files));
                }
                GuiEvent::AttachmentSent { thread_id, msg } => {
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        t.preview = msg.text.clone();
                        t.time = msg.time.clone();
                        if !t.messages.iter().any(|m| !m.id.is_empty() && m.id == msg.id) {
                            t.messages.push(msg);
                            t.messages.sort_by_key(|m| m.ts);
                        }
                        self.persist_threads_async();
                    }
                    self.show_toast(format!("Đã gửi tệp lúc {}", crate::ui::clock()));
                }
                GuiEvent::QuoteSent {
                    thread_id,
                    text,
                    msg_id,
                    quoted,
                } => {
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        t.preview = text.clone();
                        let now = crate::ui::clock();
                        t.time = now.clone();
                        let final_id = if msg_id.is_empty() {
                            format!("out_{}", crate::login::unix_now())
                        } else {
                            msg_id
                        };
                        if !t.messages.iter().any(|m| !m.id.is_empty() && m.id == final_id) {
                            t.messages.push(ChatMessage {
                                id: final_id,
                                sender: "Tôi".into(),
                                text,
                                time: now,
                                is_outgoing: true,
                                ts: (crate::login::unix_now() * 1000) as i64,
                                reply_to_id: Some(quoted.id.clone()),
                                reply_to_sender: Some(quoted.sender.clone()),
                                reply_to_text: Some(quoted.text.clone()),
                                ..Default::default()
                            });
                            t.messages.sort_by_key(|m| m.ts);
                        }
                        self.persist_threads_async();
                    }
                    self.status_msg = format!("Đã gửi trả lời lúc {}", crate::ui::clock());
                }
                GuiEvent::Reacted {
                    thread_id,
                    msg_id,
                    ts,
                    reaction,
                } => {
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        if let Some(m) = t.messages.iter_mut().find(|m| {
                            (!m.id.is_empty() && m.id == msg_id) || (m.id.is_empty() && m.ts == ts)
                        }) {
                            m.reactions = vec![reaction];
                        }
                        self.persist_threads_async();
                    }
                    self.status_msg = "Đã thả cảm xúc".into();
                }
                GuiEvent::MessageDeleted {
                    thread_id,
                    msg_id,
                    ts,
                } => {
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        t.messages.retain(|m| {
                            !((!msg_id.is_empty() && m.id == msg_id)
                                || (msg_id.is_empty() && m.ts == ts))
                        });
                        if let Some(last) = t.messages.last() {
                            t.preview = last.text.clone();
                        }
                        self.persist_threads_async();
                    }
                    self.status_msg = "Đã xóa tin nhắn ở phía bạn".into();
                }
                GuiEvent::MessageRecalled {
                    thread_id,
                    msg_id,
                    ts,
                } => {
                    if let Some(t) = self.threads.iter_mut().find(|t| t.id == thread_id) {
                        if let Some(m) = t.messages.iter_mut().find(|m| {
                            (!msg_id.is_empty() && m.id == msg_id)
                                || (msg_id.is_empty() && m.ts == ts)
                        }) {
                            m.text = "[Tin nhắn đã thu hồi]".into();
                            m.sticker_id = None;
                            m.link_url = None;
                            m.link_thumb = None;
                        }
                        if let Some(last) = t.messages.last() {
                            t.preview = last.text.clone();
                        }
                        self.persist_threads_async();
                    }
                    self.status_msg = "Đã thu hồi tin nhắn với mọi người".into();
                }
                GuiEvent::StickerImageReady { key, image, _permit } => {
                    ctx.data_mut(|data| {let mut failed=data.get_temp::<HashSet<String>>(Id::new("failed_images")).unwrap_or_default();failed.remove(&key);data.insert_temp(Id::new("failed_images"),failed);});
                    self.loading_stickers.remove(&key);
                    let tex = ctx.load_texture(&key, image, TextureOptions::LINEAR);
                    self.sticker_textures.insert(key, tex);
                }
                GuiEvent::ImageFailed {key} => {
                    if key.starts_with("ava_") {
                        self.loading_stickers.remove(&key);
                        ctx.data_mut(|data|data.insert_temp(Id::new(("avatar_retry",&key)),std::time::Instant::now()+Duration::from_secs(60)));
                    }

                    ctx.data_mut(|data| {let mut failed=data.get_temp::<HashSet<String>>(Id::new("failed_images")).unwrap_or_default();failed.insert(key);data.insert_temp(Id::new("failed_images"),failed);});
                }
                GuiEvent::AliasesUpdated {owner,result} => {
                    if owner==self.user_uin {self.alias_sync_pending=false;if let Ok(aliases)=result {if self.nicknames!=aliases {self.nicknames=aliases;self.sidebar_revision=self.sidebar_revision.wrapping_add(1);}}}
                }
                GuiEvent::MuteSnapshot{owner,result,requested}=>{if owner==self.user_uin {match result{Ok(map)=>{if self.settings.server_mutes.get(&owner)!=Some(&map){self.settings.server_mutes.insert(owner,map);self.settings.save();}if requested{self.show_toast("Đã đồng bộ trạng thái thông báo.");}},Err(error)=>{if requested{self.show_toast(error);}}}}},
                GuiEvent::SeenResult{owner,id,msg,ok}=>{
                    if owner==self.user_uin {if let Some((current,_,confirmed))=self.seen_requests.get_mut(&id){if *current==msg{*confirmed=ok;}}}
                    if owner==self.user_uin&&ok {
                        let points=self.settings.server_seen_ids.entry(owner).or_default();
                        if points.get(&id).is_none_or(|p|crate::read_sync::compare(&msg,p).is_some_and(|o|o.is_gt())){points.insert(id,msg);self.settings.save();}
                    }
                }
                GuiEvent::DocumentReady{id,result}=>{if id==self.document_id {if let Some((_,state))=&mut self.document_preview {*state=Some(result);}}},
                GuiEvent::PickedAttachments {thread_id,files} => self.stage_files(&thread_id, files),
                GuiEvent::ClipboardReady {thread_id,result} => {
                    self.clipboard_loading=false;
                    if self.threads.get(self.selected_thread_index).is_some_and(|t|t.id==thread_id) {
                        match result {
                            Ok(crate::clipboard::Contents::Image(image))=>{
                                self.pending_clipboard_thread=Some(thread_id.clone());
                                let path=image.path.to_path_buf();let texture=ctx.load_texture("clipboard_preview",image.preview,TextureOptions::LINEAR);
                                if self.pending_clipboard_files.len()+usize::from(self.pending_clipboard_image.is_some())>=20 {self.show_toast("Đã đủ 20 tệp; hãy gửi trước.");continue;}
                                if let Some((old,_,_,_))=self.pending_clipboard_image.take(){
                                    if let Some(temp)=self.clipboard_temp.take(){self.staged_temps.insert(old.clone(),temp);}
                                    self.pending_clipboard_files.push(old);
                                }
                                self.pending_clipboard_image=Some((path,image.width,image.height,texture));self.clipboard_temp=Some(image.path);self.composer_sticker_selected=None;self.composer_focus_pending=true;
                            }
                            Ok(crate::clipboard::Contents::Files(files))=>self.stage_files(&thread_id,files),
                            Ok(crate::clipboard::Contents::Text(text))=>{
                                insert_clipboard_text(ctx,&thread_id,&mut self.input_message,&text);self.composer_focus_pending=true;
                            }
                            Ok(crate::clipboard::Contents::Empty)=>self.show_toast("Clipboard không có ảnh, tệp hoặc văn bản có thể dán"),
                            Err(error)=>self.show_toast(error),
                        }
                    }
                }
                GuiEvent::CallSupportReady(report) => {self.call_support=Some(report);self.checking_call_support=false;}
                GuiEvent::InlineVideoReady {url,path} => {
                    if self.video_loading_url.as_deref()==Some(&url) {
                        self.video_loading_url=None;
                        match crate::inline_video::InlineVideo::new(url,path,ctx.clone()) {
                            Ok(player)=>self.inline_video=Some(player),
                            Err(error)=>self.show_toast(&error.to_string()),
                        }
                    }
                }
                GuiEvent::InlineVideoFailed {url} => {
                    if self.video_loading_url.as_deref()==Some(&url) {self.video_loading_url=None;self.show_toast("Không tải được video. Tệp có thể đã hết hạn hoặc lớn hơn 256 MB.");}
                }
                GuiEvent::StickerStoreLoaded(packs) => {
                    self.sticker_store_loading = false;
                    let count = packs.len();
                    self.sticker_store_packs = packs;
                    self.status_msg = format!("Đã tải Kho Nhãn Dán Zalo ({count} bộ nhãn)");
                }
                GuiEvent::StickerPackFailed{cate_id}=>{self.loading_sticker_packs.remove(&cate_id);}
                GuiEvent::StickerPackItemsLoaded {
                    cate_id,
                    name,
                    items,
                } => {
                    self.loading_sticker_packs.remove(&cate_id);
                    let count = items.len();
                    if !self.pinned_sticker_packs.iter().any(|(id, _)| *id == cate_id) {
                        self.pinned_sticker_packs.insert(0, (cate_id, name.clone()));
                    }
                    self.sticker_pack_items.insert(cate_id, items);
                    self.status_msg = format!("Đã mở bộ nhãn \"{name}\" ({count} nhãn dán)");
                }
                GuiEvent::StickerSearchResults { keyword, items } => {
                    if keyword!=self.sticker_search_query.trim(){continue;}
                    self.sticker_search_loading = false;
                    let count = items.len();
                    self.sticker_search_results = items;
                    self.status_msg =
                        format!("Tìm thấy {count} nhãn dán cho từ khóa \"{keyword}\"");
                }
                GuiEvent::StickerSuggestKeywordsLoaded(kws) => {
                    for k in kws {
                        self.sticker_suggest_keywords.insert(k);
                    }
                }
                GuiEvent::ComposerStickerSuggestions { keyword, items } => {
                    self.composer_sticker_loading.remove(&keyword);
                    self.composer_sticker_cache.insert(keyword, items);
                }
                GuiEvent::LinkPreviewReady(meta) => {
                    self.loading_link_previews.remove(&meta.url);
                    if !meta.thumb.is_empty() {
                        let key = format!("thumb_{}", crate::crypto::md5_hex(&meta.thumb));
                        if !self.sticker_textures.contains_key(&key)
                            && self.loading_stickers.insert(key.clone())
                        {
                            if let Some(tx) = WORKER_TX.get() {
                                let _ = tx.send(WorkerCmd::FetchStickerImage {
                                    key,
                                    url: meta.thumb.clone(),
                                });
                            }
                        }
                    }
                    let mut updated_any = false;
                    for t in &mut self.threads {
                        for m in &mut t.messages {
                            let matches_url = m.link_url.as_deref() == Some(meta.url.as_str())
                                || crate::chat::extract_first_url(&m.text).as_deref()
                                    == Some(meta.url.as_str());
                            if matches_url {
                                if m.link_url.is_none() {
                                    m.link_url = Some(meta.url.clone());
                                    updated_any = true;
                                }
                                if (m.link_title.is_none()
                                    || m.link_title.as_deref() == Some(meta.url.as_str()))
                                    && !meta.title.is_empty()
                                {
                                    m.link_title = Some(meta.title.clone());
                                    updated_any = true;
                                }
                                if m.link_desc.is_none() && !meta.desc.is_empty() {
                                    m.link_desc = Some(meta.desc.clone());
                                    updated_any = true;
                                }
                                let old_thumb_expired = m
                                    .link_thumb
                                    .as_deref()
                                    .map(|th| {
                                        th.is_empty()
                                            || (th.contains("zpcloud.zdn.vn")
                                                && !self.sticker_textures.contains_key(&format!(
                                                    "thumb_{}",
                                                    crate::crypto::md5_hex(th)
                                                )))
                                    })
                                    .unwrap_or(true);
                                if old_thumb_expired && !meta.thumb.is_empty() {
                                    m.link_thumb = Some(meta.thumb.clone());
                                    updated_any = true;
                                }
                                if m.link_src.is_none() && !meta.src.is_empty() {
                                    m.link_src = Some(meta.src.clone());
                                    updated_any = true;
                                }
                            }
                        }
                    }
                    self.link_metadata_cache.insert(meta.url.clone(), meta);
                    if updated_any {
                        self.persist_threads_async();
                    }
                }
                GuiEvent::FriendStatusChecked { user_id, status } => {
                    self.checking_friend_status.remove(&user_id);
                    self.friend_status_map.insert(user_id.clone(), status);
                    if let Some(ref mut prof) = self.phone_lookup_result {
                        if prof.user_id == user_id {
                            prof.friendship = status;
                        }
                    }
                }
                GuiEvent::PhoneLookupSuccess(res) => {
                    self.phone_lookup_loading = false;
                    self.phone_lookup_error = None;
                    self.phone_modal_open = true;
                    self.show_toast(format!(
                        "Đã tìm thấy tài khoản: {}",
                        res.display_name
                    ));
                    self.friend_status_map
                        .insert(res.user_id.clone(), res.friendship);
                    self.phone_lookup_result = Some(res);
                }
                GuiEvent::PhoneLookupFailed(err) => {
                    self.phone_lookup_loading = false;
                    self.phone_lookup_result = None;
                    self.phone_modal_open = true;
                    self.phone_lookup_error = Some(err);
                }
                GuiEvent::SendFailed {
                    thread_id,
                    text,
                    error,
                } => {
                    let current = self.threads.get(self.selected_thread_index).is_some_and(|t|t.id==thread_id);
                    if current && self.input_message.is_empty() && !text.is_empty() {
                        self.input_message = text;
                    }
                    if current { self.send_error=Some(format!("Không gửi được: {error}")); }
                    self.show_toast(format!("Không gửi được: {error}"));
                }
                GuiEvent::CallStateChanged(state) => {
                    if state == "free" {
                        // Keep modal open if there is a rejection reason so the user can read it
                        let has_error = self
                            .active_call
                            .as_ref()
                            .and_then(|c| c.error_reason.as_ref())
                            .is_some();
                        self.sticker_textures.remove("call_remote_video");
                        self.sticker_textures.remove("call_local_video");
                        if !has_error {
                            self.active_call = None;
                        }
                    } else if let Some(ref mut call) = self.active_call {
                        if state == "incall" || state == "connected" {
                            call.is_incoming_ringing = false;
                        }
                        if call.error_reason.is_none() {
                            call.state_label = match state.as_str() {
                                "calling" | "ringing" => "Đang đổ chuông…".into(),
                                "incoming_ringing" => "Cuộc gọi đến đang đổ chuông…".into(),
                                "connecting" => "Đang kết nối luồng âm thanh/video…".into(),
                                "incall" | "connected" => "Đang trong cuộc gọi (Pure-Rust VoIP)".into(),
                                _ => format!("Đang kết nối ({state})…"),
                            };
                        }
                    }
                }
                GuiEvent::IncomingCall {
                    call_id: _,
                    caller_id,
                    caller_name,
                    is_video,
                    is_group,
                } => {
                    let resolved_name = self
                        .threads
                        .iter()
                        .find(|t| t.id == caller_id)
                        .map(|t| t.name.clone())
                        .unwrap_or(caller_name);
                    self.status_msg = format!(
                        "📲 Cuộc gọi {} đến từ {resolved_name}…",
                        if is_video { "video" } else { "thoại" }
                    );
                    self.active_call = Some(ActiveCallOverlay {
                        partner_id: caller_id.clone(),
                        partner_name: resolved_name,
                        is_video,
                        is_group,
                        state_label: "Cuộc gọi đến đang đổ chuông…".into(),
                        started_at: std::time::Instant::now(),
                        mic_muted: false,
                        cam_enabled: is_video,
                        is_incoming_ringing: true,
                        error_code: None,
                        error_reason: None,
                    });
                    if self.settings.enable_notifications && !self.settings.muted(&self.user_uin,&caller_id,false) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                            egui::UserAttentionType::Critical,
                        ));
                    }
                }
                GuiEvent::CallRejected { code, reason } => {
                    self.status_msg = format!("⚠️ Từ chối cuộc gọi (mã {code}): {reason}");
                    if let Some(ref mut call) = self.active_call {
                        call.state_label = "Không thể thực hiện cuộc gọi".into();
                        call.error_code = Some(code);
                        call.error_reason = Some(reason);
                    }
                }
                GuiEvent::StatusUpdate(msg) => {
                    self.status_msg = msg;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Lightweight Background Session Worker (2-thread Tokio pool, off-UI disk I/O)
// ---------------------------------------------------------------------------


// ---------------------------------------------------------------------------
// Main eframe::App Implementation
// ---------------------------------------------------------------------------

impl ZaloGuiApp {pub fn prefer_phone_sync_once(&mut self){self.phone_sync_on_start=true;}}

impl eframe::App for ZaloGuiApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.inline_video=None;
        self.settings.save();
        if self.is_logged_in && !self.settings.remember_login && !crate::account_storage::restarting(){crate::account_storage::request_forget_on_exit();}
        if self.is_logged_in {crate::chat::save_threads_cache(&self.threads);}
    }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if std::path::Path::new("activate.request").exists() {
            let _=std::fs::remove_file("activate.request");
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::Q)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.theme_dirty {
            self.palette().apply_to_ctx(ctx);
            self.theme_dirty = false;
        }

        ctx.input(|i| self.ime_state.update(&i.events));
        self.sticker_textures.begin_frame();
        let retry=ctx.data(|d|d.get_temp::<std::time::Instant>(Id::new("image_retry_tick"))).is_none_or(|t|t.elapsed()>=Duration::from_secs(60));
        if retry{
            ctx.data_mut(|d|{
                let failed=d.get_temp::<HashSet<String>>(Id::new("failed_images")).unwrap_or_default();
                for key in &failed {self.loading_stickers.remove(key);}
                d.insert_temp(Id::new("failed_images"),HashSet::<String>::new());
                d.insert_temp(Id::new("image_retry_tick"),std::time::Instant::now());
            });
        }
        self.check_events(ctx);
        let mut read_changed=false;
        for ((owner,id,group),point) in crate::read_sync::drain(){
            if owner!=self.user_uin{continue;}
            if let Some(t)=self.threads.iter().find(|t|t.id.trim_start_matches("group_").trim_start_matches('g')==id.trim_start_matches('g')&&t.is_group==group){
                let cursors=self.settings.server_seen_ids.entry(owner.clone()).or_default();
                let cursor=cursors.entry(t.id.clone()).or_default();
                if crate::read_sync::compare(cursor,&point).is_some_and(|o|o.is_gt()){continue;}
                if *cursor!=point{*cursor=point.clone();read_changed=true;}
                let local=self.settings.read_points.get(&owner).and_then(|p|p.get(&t.id)).copied().unwrap_or(0);
                let n=t.messages.iter().filter(|m|!m.is_outgoing&&crate::read_sync::unread(&m.id,m.ts,local,Some(&point))).count();
                if n==0{self.unread_counts.remove(&t.id);}else{self.unread_counts.insert(t.id.clone(),n);}
                if let Some(ts)=t.messages.iter().filter(|m|crate::read_sync::compare(&m.id,&point).is_some_and(|o|!o.is_gt())).map(|m|m.ts).max(){
                    let p=self.settings.read_points.entry(owner).or_default().entry(t.id.clone()).or_default();
                    if ts>*p{*p=ts;read_changed=true;}
                }
            }
        }
        if read_changed{self.settings.save();self.sidebar_revision=self.sidebar_revision.wrapping_add(1);}
        if self.is_logged_in&&ctx.input(|i|i.focused)&&!self.settings_modal_open{
            let due=ctx.data(|d|d.get_temp::<std::time::Instant>(Id::new("seen_tick"))).is_none_or(|t|t.elapsed()>=Duration::from_secs(2));
            if due{self.mark_thread_read(self.selected_thread_index);ctx.data_mut(|d|d.insert_temp(Id::new("seen_tick"),std::time::Instant::now()));}
        }
        if self.is_logged_in&&ctx.input(|i|i.focused) {
            if let Some(t)=self.threads.get(self.selected_thread_index) {
                if self.unread_counts.remove(&t.id).is_some() {
                    self.mark_thread_read(self.selected_thread_index);
                    self.sidebar_revision=self.sidebar_revision.wrapping_add(1);
                }
            }
        }
        if !self.is_logged_in || self.pending_clipboard_thread.as_deref().is_some_and(|id|self.threads.get(self.selected_thread_index).map(|t|t.id.as_str())!=Some(id)) {
            self.pending_clipboard_image=None;self.clipboard_temp=None;self.pending_clipboard_files.clear();self.staged_temps.clear();self.pending_clipboard_thread=None;
        }
        if self.is_logged_in && !self.alias_sync_pending && self.last_alias_sync.elapsed()>=Duration::from_secs(300) {
            if let Some(tx)=WORKER_TX.get(){self.alias_sync_pending=true;self.last_alias_sync=std::time::Instant::now();let _=tx.send(WorkerCmd::RefreshAliases);}
        }
        if !self.is_logged_in {self.inline_video=None;self.video_loading_url=None;}
        let mut video_state=crate::inline_video::VideoUiState::default();
        if let Some(player)=self.inline_video.as_ref() {
            let key=crate::inline_video::texture_key(&player.url);
            if let Some(image)=player.take_frame() {
                if let Some(texture)=self.sticker_textures.get_mut(&key) {texture.set(image,TextureOptions::LINEAR);}
                else {self.sticker_textures.insert(key.clone(),ctx.load_texture(&key,image,TextureOptions::LINEAR));}
            }
            video_state=player.state();
        }
        video_state.loading=self.video_loading_url.clone();
        ctx.data_mut(|data|data.insert_temp(crate::inline_video::state_id(),video_state));

        // Polling lives in the worker. This slow wake only handles maintenance
        // (activation request, alias refresh) when there are no input events.
        ctx.request_repaint_after(Duration::from_secs(3));

        let pal = self.palette();

        Self::handle_frameless_resize(ctx);
        self.render_custom_title_bar(ctx, &pal);
        if self.is_logged_in && crate::logger::session_storage_failed() {
            egui::TopBottomPanel::top("session_storage_warning").show(ctx, |ui| {
                ui.colored_label(egui::Color32::YELLOW,
                    "Không lưu được phiên an toàn. Bạn sẽ cần đăng nhập lại sau khi đóng ứng dụng. Hãy mở khóa kho mật khẩu hệ điều hành.");
            });
        }
        if self.is_logged_in && crate::logger::history_storage_failed() {
            egui::TopBottomPanel::top("history_storage_warning").show(ctx, |ui| {
                ui.colored_label(egui::Color32::YELLOW,
                    "Không đọc/ghi được một phần lịch sử an toàn. Dữ liệu cũ được giữ lại; hãy kiểm tra kho mật khẩu và dung lượng đĩa, rồi mở lại ứng dụng.");
            });
        }
        if self.is_logged_in {
            egui::TopBottomPanel::top("history_progress").show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(if self.history_status.is_empty(){"Lịch sử tin nhắn"}else{&self.history_status});
                    if self.history_sync_active && ui.small_button("Dừng tải").clicked() {
                        if let Some(tx)=WORKER_TX.get(){let _=tx.send(WorkerCmd::CancelHistory);}
                    }
                    if !self.history_sync_active && ui.small_button("Đồng bộ từ Android").clicked() {
                        self.history_sync_active=true;
                        if let Some(tx)=WORKER_TX.get(){let _=tx.send(WorkerCmd::SyncPhone);}
                    }
                    if !self.history_sync_active && ui.small_button("Tải lại từ máy chủ").clicked() {
                        self.history_sync_active=true;
                        if let Some(tx)=WORKER_TX.get(){let _=tx.send(WorkerCmd::SyncHistory);}
                    }
                    if !self.history_sync_active && ui.small_button("Android V1").on_hover_text("Thử trực tiếp giao thức Android V1 khi đồng bộ tự động chưa lấy được lịch sử").clicked(){
                        self.history_sync_active=true;
                        if let Some(tx)=WORKER_TX.get(){let _=tx.send(WorkerCmd::SyncPhoneV1);}
                    }
                });
            });
        }
        // Dev Inspector Panel
        if self.dev_mode && self.dev_panel_open {
            egui::TopBottomPanel::bottom("dev_inspector")
                .resizable(true)
                .default_height(250.0)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.strong("Dev Inspector & Protocol Scanner");
                        ui.separator();
                        ui.selectable_value(
                            &mut self.dev_tab,
                            DevTab::Logs,
                            "Lưu lượng mạng (Logs)",
                        );
                        ui.selectable_value(
                            &mut self.dev_tab,
                            DevTab::Scanner,
                            "Quét lỗi hệ thống (Scanner)",
                        );
                        ui.selectable_value(
                            &mut self.dev_tab,
                            DevTab::CryptoState,
                            "Trạng thái Crypto & Keys",
                        );

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Làm mới quét").clicked() {
                                self.scanner_findings = logger::scan_logs();
                            }
                            if ui.button("Xóa log").clicked() {
                                logger::clear_entries();
                                self.selected_log = None;
                                self.scanner_findings.clear();
                            }
                        });
                    });
                    ui.separator();

                    match self.dev_tab {
                        DevTab::Logs => self.render_dev_logs(ui),
                        DevTab::Scanner => self.render_dev_scanner(ui),
                        DevTab::CryptoState => self.render_dev_crypto(ui),
                    }
                });
        }

        // Main Workspace
        if self.persistence_dirty.get() {
            self.sidebar_revision = self.sidebar_revision.wrapping_add(1);
        }
        if !self.is_logged_in {
            egui::CentralPanel::default()
                .frame(egui::Frame::none().fill(pal.bg_chat_canvas))
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().id_salt("login_scroll").auto_shrink([false,false]).show(ui,|ui|self.render_login_screen(ui,&pal));
                });
        } else {
            self.render_chat_workspace(ctx, &pal);
        }
        if !self.is_logged_in {self.document_preview=None;}
        if let Some((title,state))=&self.document_preview {
            let mut open=true;
            egui::Window::new("Xem trước tài liệu").id(Id::new("document_preview")).open(&mut open)
                .default_size(Vec2::new(640.0,460.0)).show(ctx,|ui|{
                    ui.heading(title);ui.separator();
                    match state {
                        None=>{ui.spinner();ui.label("Đang đọc tài liệu…");},
                        Some(Err(error))=>{ui.label(error);},
                        Some(Ok(preview))=>{
                            if preview.truncated {ui.label("Chỉ hiển thị phần đầu tài liệu.");}
                            egui::ScrollArea::both().auto_shrink([false,false]).show(ui,|ui|{
                                match crate::document_preview::extension(title).as_deref() {
                                    Some("md"|"markdown")=>{
                                        for line in preview.text.lines().take(1000) {
                                            let n=line.bytes().take_while(|c|*c==b'#').count();
                                            if (1..=6).contains(&n)&&line.as_bytes().get(n)==Some(&b' '){ui.label(RichText::new(line[n+1..].trim()).size((23.0-n as f32*1.5).max(15.0)).strong());}
                                            else{ui.label(line);}
                                        }
                                    },
                                    _=>{ui.add(egui::Label::new(RichText::new(&preview.text).monospace()).selectable(true));}
                                }
                            });
                        }
                    }
                });
            if !open {self.document_preview=None;self.document_id=self.document_id.wrapping_add(1);}
        }

        if self.persistence_dirty.replace(false) {
            self.sidebar_revision = self.sidebar_revision.wrapping_add(1);
            if let Some(tx)=WORKER_TX.get(){let _=tx.send(WorkerCmd::UpdatePollThreads { known_threads:self.poll_thread_metadata() });}
            if let Some(slot)=PERSIST_SLOT.get() { slot.replace(self.threads.clone()); }
        }

        if !ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            let screen = ctx.screen_rect();
            ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                Id::new("window_border_overlay"),
            ))
            .rect_stroke(
                screen.shrink(0.5),
                Rounding::ZERO,
                Stroke::new(1.0_f32, pal.border),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Screen Renderers
// ---------------------------------------------------------------------------

impl ZaloGuiApp {
    fn handle_frameless_resize(ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            return;
        }
        let screen = ctx.screen_rect();
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
            return;
        };
        let border = 5.0_f32;
        let corner = 9.0_f32;
        let left = (pos.x - screen.left()).abs() <= border;
        let right = (screen.right() - pos.x).abs() <= border;
        let top = (pos.y - screen.top()).abs() <= border;
        let bottom = (screen.bottom() - pos.y).abs() <= border;

        let left_c = (pos.x - screen.left()).abs() <= corner;
        let right_c = (screen.right() - pos.x).abs() <= corner;
        let top_c = (pos.y - screen.top()).abs() <= corner;
        let bottom_c = (screen.bottom() - pos.y).abs() <= corner;

        let dir_and_cursor = if top_c && left_c && (top || left) {
            Some((egui::ResizeDirection::NorthWest, CursorIcon::ResizeNwSe))
        } else if top_c && right_c && (top || right) {
            Some((egui::ResizeDirection::NorthEast, CursorIcon::ResizeNeSw))
        } else if bottom_c && left_c && (bottom || left) {
            Some((egui::ResizeDirection::SouthWest, CursorIcon::ResizeNeSw))
        } else if bottom_c && right_c && (bottom || right) {
            Some((egui::ResizeDirection::SouthEast, CursorIcon::ResizeNwSe))
        } else if left {
            Some((egui::ResizeDirection::West, CursorIcon::ResizeHorizontal))
        } else if right {
            Some((egui::ResizeDirection::East, CursorIcon::ResizeHorizontal))
        } else if top {
            Some((egui::ResizeDirection::North, CursorIcon::ResizeVertical))
        } else if bottom {
            Some((egui::ResizeDirection::South, CursorIcon::ResizeVertical))
        } else {
            None
        };

        if let Some((dir, cursor)) = dir_and_cursor {
            ctx.set_cursor_icon(cursor);
            if ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
            }
        }
    }

    fn render_custom_title_bar(&mut self, ctx: &egui::Context, pal: &ThemePalette) {
        let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let total_unread: usize = self.unread_counts.values().sum();

        egui::TopBottomPanel::top("custom_title_bar")
            .exact_height(32.0)
            .frame(
                egui::Frame::none()
                    .fill(pal.bg_app)
                    .inner_margin(Margin {
                        left: 12.0,
                        right: 0.0,
                        top: 0.0,
                        bottom: 0.0,
                    })
                    .stroke(Stroke::new(1.0_f32, pal.border)),
            )
            .show(ctx, |ui| {
                let bar_rect = ui.max_rect();
                let mut buttons_left_x = bar_rect.right();

                ui.horizontal_centered(|ui| {
                    // 1. App Logo (20x20)
                    let (logo_rect, _) =
                        ui.allocate_exact_size(Vec2::new(20.0, 20.0), Sense::hover());
                    if let Some(tex) = &self.app_logo_texture {
                        ui.painter().image(
                            tex.id(),
                            logo_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    } else {
                        ui.painter()
                            .rect_filled(logo_rect, Rounding::same(5.0), pal.primary);
                    }

                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Zalo")
                            .color(pal.text_primary)
                            .size(13.5)
                            .strong(),
                    );

                    // Subtle "Native v0.0.1" pill badge
                    egui::Frame::none()
                        .fill(pal.primary.linear_multiply(0.14))
                        .rounding(Rounding::same(4.0))
                        .inner_margin(Margin::symmetric(5.0, 1.5))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!("Native v{}", env!("CARGO_PKG_VERSION")))
                                    .color(pal.primary)
                                    .size(10.5)
                                    .strong(),
                            );
                        });

                    if total_unread > 0 {
                        ui.add_space(4.0);
                        egui::Frame::none()
                            .fill(pal.danger)
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::symmetric(6.0, 1.5))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("{total_unread} tin mới"))
                                        .color(Color32::WHITE)
                                        .size(10.5)
                                        .strong(),
                                );
                            });
                    } else if self.is_logged_in && !self.user_name.is_empty() {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!("·  {}", self.user_name))
                                .color(pal.text_muted)
                                .size(12.0),
                        );
                    }

                    // 2. Right-side Window Control Buttons
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;

                        // Close Button (46x32)
                        let (close_rect, close_resp) =
                            ui.allocate_exact_size(Vec2::new(46.0, 32.0), Sense::click());
                        if close_resp.hovered() {
                            ui.painter().rect_filled(
                                close_rect,
                                Rounding::ZERO,
                                Color32::from_rgb(232, 17, 35),
                            );
                        }
                        let close_fg = if close_resp.hovered() {
                            Color32::WHITE
                        } else {
                            pal.text_secondary
                        };
                        let cc = close_rect.center();
                        let d = 4.6_f32;
                        ui.painter().line_segment(
                            [Pos2::new(cc.x - d, cc.y - d), Pos2::new(cc.x + d, cc.y + d)],
                            Stroke::new(1.4_f32, close_fg),
                        );
                        ui.painter().line_segment(
                            [Pos2::new(cc.x + d, cc.y - d), Pos2::new(cc.x - d, cc.y + d)],
                            Stroke::new(1.4_f32, close_fg),
                        );
                        let close_resp=close_resp.on_hover_text("Thoát ứng dụng");
                        if close_resp.clicked() || close_resp.secondary_clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }

                        // Maximize / Restore Button (46x32)
                        let (max_rect, max_resp) =
                            ui.allocate_exact_size(Vec2::new(46.0, 32.0), Sense::click());
                        if max_resp.hovered() {
                            ui.painter()
                                .rect_filled(max_rect, Rounding::ZERO, pal.bg_hover);
                        }
                        let max_fg = if max_resp.hovered() {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        };
                        let mc = max_rect.center();
                        if is_maximized {
                            let back = Rect::from_center_size(
                                Pos2::new(mc.x + 1.2, mc.y - 1.2),
                                Vec2::splat(7.8),
                            );
                            let front = Rect::from_center_size(
                                Pos2::new(mc.x - 1.2, mc.y + 1.2),
                                Vec2::splat(7.8),
                            );
                            ui.painter()
                                .rect_stroke(back, Rounding::same(1.0), Stroke::new(1.25_f32, max_fg));
                            ui.painter().rect_filled(
                                front,
                                Rounding::same(1.0),
                                if max_resp.hovered() {
                                    pal.bg_hover
                                } else {
                                    pal.bg_app
                                },
                            );
                            ui.painter()
                                .rect_stroke(front, Rounding::same(1.0), Stroke::new(1.25_f32, max_fg));
                        } else {
                            let sq = Rect::from_center_size(mc, Vec2::splat(9.5));
                            ui.painter()
                                .rect_stroke(sq, Rounding::same(1.2), Stroke::new(1.3_f32, max_fg));
                        }
                        if max_resp
                            .on_hover_text(if is_maximized {
                                "Khôi phục kích thước"
                            } else {
                                "Phóng to toàn màn hình"
                            })
                            .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_maximized));
                        }

                        // Minimize Button (46x32)
                        let (min_rect, min_resp) =
                            ui.allocate_exact_size(Vec2::new(46.0, 32.0), Sense::click());
                        if min_resp.hovered() {
                            ui.painter()
                                .rect_filled(min_rect, Rounding::ZERO, pal.bg_hover);
                        }
                        let min_fg = if min_resp.hovered() {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        };
                        let mnc = min_rect.center();
                        ui.painter().line_segment(
                            [Pos2::new(mnc.x - 5.0, mnc.y), Pos2::new(mnc.x + 5.0, mnc.y)],
                            Stroke::new(1.4_f32, min_fg),
                        );
                        if min_resp.on_hover_text("Thu nhỏ").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }

                        // Quick Theme Toggle (36x32)
                        let (th_rect, th_resp) =
                            ui.allocate_exact_size(Vec2::new(36.0, 32.0), Sense::click());
                        if th_resp.hovered() {
                            ui.painter()
                                .rect_filled(th_rect, Rounding::ZERO, pal.bg_hover);
                        }
                        let th_icon = if self.dark_mode {
                            lucide::SUN
                        } else {
                            lucide::MOON
                        };
                        ui.painter().text(
                            th_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            th_icon,
                            FontId::proportional(13.5),
                            if th_resp.hovered() {
                                pal.text_primary
                            } else {
                                pal.text_muted
                            },
                        );
                        if th_resp
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text("Chuyển đổi giao diện Sáng / Tối")
                            .clicked()
                        {
                            self.dark_mode = !self.dark_mode;
                            self.theme_dirty = true;
                        }

                        buttons_left_x = th_rect.left();

                        if !self.is_logged_in && !self.threads.is_empty() {
                            ui.add_space(8.0);
                            let hist_btn = egui::Button::new(
                                RichText::new("Xem lịch sử đã lưu")
                                    .size(11.5)
                                    .color(pal.primary)
                                    .strong(),
                            )
                            .fill(pal.primary.linear_multiply(0.12))
                            .stroke(Stroke::new(1.0_f32, pal.primary))
                            .rounding(Rounding::same(5.0));
                            let r = ui
                                .add(hist_btn)
                                .on_hover_cursor(CursorIcon::PointingHand);
                            buttons_left_x = r.rect.left() - 8.0;
                            if r.clicked() {
                                self.is_logged_in = true;
                            }
                        }
                    });
                });

                // 3. Interactive drag / double-click region covering everything left of the control buttons
                let drag_rect = Rect::from_min_max(
                    bar_rect.min,
                    Pos2::new((buttons_left_x - 2.0).max(bar_rect.left() + 40.0), bar_rect.max.y),
                );
                let drag_resp = ui.interact(
                    drag_rect,
                    Id::new("custom_title_bar_drag"),
                    Sense::click_and_drag(),
                );
                if drag_resp.double_clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_maximized));
                } else if drag_resp.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
            });
    }

    fn render_login_screen(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        ui.vertical_centered(|ui| {
            let avail_h = ui.available_height().min(ui.ctx().screen_rect().height());
            ui.add_space((avail_h * 0.08).max(20.0));
            if let Some(tex) = &self.app_logo_texture {
                ui.image((tex.id(), Vec2::new(64.0, 64.0)));
                ui.add_space(10.0);
            }
            ui.label(
                RichText::new("Đăng nhập Zalo")
                    .color(pal.primary)
                    .size(26.0)
                    .strong(),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("Khởi chạy nhẹ, bảo mật và đồng bộ tin nhắn thời gian thực")
                    .color(pal.text_secondary)
                    .size(13.5),
            );
            ui.add_space(18.0);

            egui::Frame::none()
                .fill(pal.bg_elevated)
                .rounding(Rounding::same(16.0))
                .stroke(Stroke::new(1.0_f32, pal.border))
                .inner_margin(Margin::symmetric(28.0, 24.0))
                .show(ui, |ui| {
                    ui.set_width(360.0);
                    ui.vertical_centered(|ui| {
                        // Segmented Tab Switcher
                        egui::Frame::none()
                            .fill(pal.bg_input)
                            .rounding(Rounding::same(10.0))
                            .inner_margin(Margin::same(4.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let tab_w = (ui.available_width() - 8.0) / 2.0;
                                    for (tab, title) in [
                                        (LoginTab::QrCode, "Quét mã QR"),
                                        (LoginTab::Password, "Số điện thoại"),
                                    ] {
                                        let active = self.login_tab == tab;
                                        let btn = egui::Button::new(
                                            RichText::new(title)
                                                .size(13.0)
                                                .color(if active {
                                                    Color32::WHITE
                                                } else {
                                                    pal.text_secondary
                                                })
                                                .strong(),
                                        )
                                        .fill(if active {
                                            pal.primary
                                        } else {
                                            Color32::TRANSPARENT
                                        })
                                        .stroke(Stroke::NONE)
                                        .rounding(Rounding::same(7.0))
                                        .min_size(Vec2::new(tab_w, 32.0));

                                        if ui
                                            .add(btn)
                                            .on_hover_cursor(CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            self.login_tab = tab;
                                        }
                                    }
                                });
                            });

                        ui.add_space(18.0);

                        match self.login_tab {
                            LoginTab::QrCode => {
                                if let Some(tex) = &self.qr_texture {
                                    egui::Frame::none()
                                        .fill(Color32::WHITE)
                                        .rounding(Rounding::same(12.0))
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .inner_margin(Margin::same(14.0))
                                        .show(ui, |ui| {
                                            ui.image((tex.id(), Vec2::new(240.0, 240.0)));
                                        });
                                } else {
                                    let (rect, _) = ui.allocate_exact_size(
                                        Vec2::new(268.0, 268.0),
                                        Sense::hover(),
                                    );
                                    ui.painter().rect_filled(
                                        rect,
                                        Rounding::same(12.0),
                                        pal.bg_input,
                                    );
                                    ui.painter().rect_stroke(
                                        rect,
                                        Rounding::same(12.0),
                                        Stroke::new(1.0_f32, pal.border),
                                    );
                                    ui.painter().text(
                                        rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        if self.login_status_msg.is_empty(){"Đang tải mã QR…"}else{"Chưa tải được mã QR"},
                                        FontId::proportional(14.5),
                                        pal.text_secondary,
                                    );
                                }

                                ui.add_space(14.0);
                                ui.label(
                                    RichText::new(&self.qr_status)
                                        .color(pal.text_primary)
                                        .size(13.5),
                                );
                                ui.add_space(12.0);

                                let refresh_btn = egui::Button::new(
                                    RichText::new("Tạo / Làm mới mã QR")
                                        .size(13.5)
                                        .color(Color32::WHITE)
                                        .strong(),
                                )
                                .fill(pal.primary)
                                .rounding(Rounding::same(8.0))
                                .min_size(Vec2::new(200.0, 36.0));

                                if ui
                                    .add(refresh_btn)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    self.login_in_progress = true;
                                    self.qr_status = "Đang xin mã QR…".into();
                                    self.login_status_msg.clear();
                                    if let Some(tx) = WORKER_TX.get() {
                                        let _ = tx.send(WorkerCmd::RequestQr);
                                    }
                                }
                            }
                            LoginTab::Password => {
                                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                    ui.label(
                                        RichText::new("Số điện thoại")
                                            .size(13.0)
                                            .color(pal.text_secondary)
                                            .strong(),
                                    );
                                    ui.add_space(4.0);
                                    ui.add_sized(
                                        [ui.available_width(), 34.0],
                                        egui::TextEdit::singleline(&mut self.phone_input)
                                            .hint_text("Ví dụ: 0912345678"),
                                    );
                                    ui.add_space(12.0);

                                    ui.label(
                                        RichText::new("Mật khẩu")
                                            .size(13.0)
                                            .color(pal.text_secondary)
                                            .strong(),
                                    );
                                    ui.add_space(4.0);
                                    ui.add_sized(
                                        [ui.available_width(), 34.0],
                                        egui::TextEdit::singleline(&mut self.password_input)
                                            .password(true)
                                            .hint_text("Nhập mật khẩu Zalo"),
                                    );
                                    ui.add_space(16.0);

                                    if !self.login_status_msg.is_empty() {
                                        ui.label(
                                            RichText::new(&self.login_status_msg)
                                                .color(pal.danger)
                                                .size(12.5),
                                        );
                                        ui.add_space(8.0);
                                    }

                                    let btn = egui::Button::new(
                                        RichText::new("Đăng nhập")
                                            .color(Color32::WHITE)
                                            .size(14.0)
                                            .strong(),
                                    )
                                    .fill(pal.primary)
                                    .rounding(Rounding::same(8.0))
                                    .min_size(Vec2::new(ui.available_width(), 38.0));

                                    if ui
                                        .add_enabled(!self.login_in_progress, btn)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        self.login_in_progress = true;
                                        self.login_status_msg = "Đang kết nối…".into();
                                        if let Some(tx) = WORKER_TX.get() {
                                            let _ = tx.send(WorkerCmd::LoginPassword {
                                                phone: self.phone_input.clone(),
                                                pass: std::mem::take(&mut self.password_input),
                                            });
                                        }
                                    }
                                });
                            }
                        }
                    });
                });
        });
    }

    fn stage_files(&mut self, thread_id: &str, files: Vec<std::path::PathBuf>) {
        if files.is_empty() || !self.threads.get(self.selected_thread_index).is_some_and(|t|t.id==thread_id) {
            return;
        }
        self.pending_clipboard_thread=Some(thread_id.to_owned());
        for path in files {
            if self.pending_clipboard_files.len()+usize::from(self.pending_clipboard_image.is_some())>=20 {break;}
            if path.is_file() && !self.pending_clipboard_files.contains(&path) {self.pending_clipboard_files.push(path);}
        }
        self.composer_sticker_selected=None;
        self.composer_focus_pending=true;
        self.send_error=None;
    }

    fn mark_thread_read(&mut self,idx:usize) {
        let Some(t)=self.threads.get(idx) else{return;};
        if let Some(m)=t.messages.iter().rev().find(|m|!m.is_outgoing&&m.receipt.is_some()&&crate::read_sync::compare(&m.id,"0").is_some_and(|o|o.is_gt())){
            let should=self.seen_requests.get(&t.id).is_none_or(|(id,time,ok)|(*id!=m.id||!*ok)&&time.elapsed()>=Duration::from_secs(10));
            if should{
                self.seen_requests.insert(t.id.clone(),(m.id.clone(),std::time::Instant::now(),false));
                if let Some(tx)=WORKER_TX.get(){let _=tx.send(WorkerCmd::MarkSeen{id:t.id.clone(),is_group:t.is_group,msg:m.id.clone(),receipt:m.receipt.clone().unwrap()});}
            }
        }
        let latest=t.messages.last().map(|m|m.ts).unwrap_or(0);
        let point=self.settings.read_points.entry(self.user_uin.clone()).or_default().entry(t.id.clone()).or_insert(0);
        if latest>*point {*point=latest;self.settings.save();}
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        let text = msg.into();
        self.status_msg = text.clone();
        self.toast_notice = Some((text, std::time::Instant::now()));
    }
}
