use super::*;

pub enum WorkerCmd {
    MarkSeen{id:String,is_group:bool,msg:String,receipt:crate::read_sync::Receipt},
    RefreshMute,
    SetMute{id:String,is_group:bool,muted:bool},
    PreviewDocument {id:u64,url:String,ext:String},
    RequestQr,
    RefreshAliases,
    ReadClipboard {thread_id:String,fallback:Option<String>},
    SendClipboardAttachments {to_id:String,is_group:bool,caption:String,files:Vec<crate::clipboard::Attachment>},
    CheckCallSupport,
    LoginPassword {
        phone: String,
        pass: String,
    },
    RefreshThreads,
    SyncHistory,
    SyncPhone,
    CancelHistory,
    PollMessages {
        known_threads: Vec<(String, String, bool)>,
    },
    UpdatePollThreads {
        known_threads: Vec<(String, String, bool)>,
    },
    LoadGroupHistory {
        group_id: String,
        is_group: bool,
    },
    SendMessage {
        to_id: String,
        text: String,
        is_group: bool,
    },
    SendQuote {
        to_id: String,
        text: String,
        quoted: ChatMessage,
        is_group: bool,
    },
    Forward {
        target_id: String,
        target_is_group: bool,
        msg: ChatMessage,
    },
    React {
        to_id: String,
        is_group: bool,
        msg: ChatMessage,
        reaction: String,
    },
    DeleteForMe {
        to_id: String,
        is_group: bool,
        msg: ChatMessage,
    },
    RecallMessage {
        to_id: String,
        is_group: bool,
        msg: ChatMessage,
    },
    SendSticker {
        to_id: String,
        sticker_id: u64,
        cate_id: u64,
        sticker_type: u32,
        is_group: bool,
    },
    PickAttachments {
        to_id: String,
        images_only: bool,
    },
    LoadInlineVideo {url:String},
    FetchStickerImage {
        key: String,
        url: String,
    },
    FetchStickerStore,
    FetchStickerPack {
        cate_id: u64,
        name: String,
    },
    SearchStickers {
        keyword: String,
    },
    SuggestComposerStickers {
        keyword: String,
    },
    ParseLinkPreview {
        url: String,
    },
    LookupPhone {
        phone: String,
    },
    StartCall {
        partner_id: String,
        partner_name: String,
        partner_avatar: Option<String>,
        is_video: bool,
        is_group: bool,
    },
    AnswerCall {
        accept: bool,
    },
    SetCallMediaState {
        is_on_mic: bool,
        is_on_cam: bool,
    },
    EndCall,
    AddFriend {
        user_id: String,
        user_name: String,
    },
    CheckFriendStatus {
        user_id: String,
    },
    AcceptFriend {
        user_id: String,
        user_name: String,
    },
    RejectFriend {
        user_id: String,
        user_name: String,
    },
    UndoFriend {
        user_id: String,
        user_name: String,
    },
    Logout,
}

pub(super) static WORKER_TX: std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<WorkerCmd>> =
    std::sync::OnceLock::new();

pub(super) fn extract_msg_id(resp: &serde_json::Value) -> String {
    resp.get("data")
        .and_then(|d| d.get("msgId"))
        .and_then(|v| match v {
            serde_json::Value::String(s) => Some(s.clone()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .unwrap_or_default()
}

pub(super) fn resp_error_code(resp: &serde_json::Value) -> Option<i64> {
    resp.get("error_code")
        .and_then(serde_json::Value::as_i64)
        .filter(|c| *c != 0)
}

pub(super) fn is_session_expired_error(err_str: &str) -> bool {
    crate::session::confirmed_session_expired(err_str) || err_str.contains("chưa đăng nhập")
}

fn login_error_message(error:&anyhow::Error)->String {
    if error.downcast_ref::<reqwest::Error>().is_some() {
        return "Chưa kết nối được Zalo. Kiểm tra mạng rồi thử đăng nhập lại.".into();
    }
    let text=error.to_string();
    if text.contains("hết thời gian")||text.to_ascii_lowercase().contains("expired") {
        "Mã QR đã hết hạn. Bấm Tạo / Làm mới mã QR để tiếp tục.".into()
    }else if text.contains("http://")||text.contains("https://") {
        "Chưa đăng nhập được. Hãy làm mới mã QR hoặc thử lại.".into()
    }else{text.chars().take(240).collect()}
}

pub(super) static PERSIST_SLOT: std::sync::OnceLock<std::sync::Arc<memory::Latest<Vec<Thread>>>> = std::sync::OnceLock::new();

pub(super) fn spawn_session_worker(session: Session, gui_tx: Sender<GuiEvent>, egui_ctx: egui::Context) {
    let slot=std::sync::Arc::new(memory::Latest::<Vec<Thread>>::default());
    if PERSIST_SLOT.set(slot.clone()).is_ok() {
        std::thread::Builder::new().name("history-writer".into()).spawn(move || loop {
            let snapshot=slot.take();
            if let Ok(mut store)=crate::store::MessageStore::open("zalo_history.db") {
                let _=crate::store::persist_threads(&mut store,&snapshot);
            }
            crate::chat::save_threads_cache(&snapshot);
            drop(snapshot);
            memory::release_unused_memory();
        }).expect("history writer");
    }

    let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel::<WorkerCmd>();
    let _ = WORKER_TX.set(cmd_tx);

    let session = std::sync::Arc::new(tokio::sync::Mutex::new(session));
    let poll_state =
        std::sync::Arc::new(tokio::sync::Mutex::new(crate::chat::PollState::default()));
    let ctrl_poll_state =
        std::sync::Arc::new(tokio::sync::Mutex::new(crate::call::CtrlPollState::default()));

    std::thread::Builder::new()
        .name("zalo-worker".into())
        .spawn(move || {
            // Lightweight 2-thread async runtime to keep memory & CPU footprint minimal
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();

            rt.block_on(async move {

                {
                    let s_kw = session.clone();
                    let gui_tx_kw = gui_tx.clone();
                    let ctx_kw = egui_ctx.clone();
                    tokio::spawn(async move {
                        let s = s_kw.lock().await.clone();
                        if s.login.is_some() {
                            if let Ok(kws) = crate::chat::fetch_sticker_suggest_keywords(&s).await {
                                if !kws.is_empty() {
                                    let _ = gui_tx_kw
                                        .send(GuiEvent::StickerSuggestKeywordsLoaded(kws));
                                    ctx_kw.request_repaint();
                                }
                            }
                        }
                    });
                }

                let call_bridge = std::sync::Arc::new(crate::call::CallBridge::spawn(
                    session.clone(),
                    gui_tx.clone(),
                    egui_ctx.clone(),
                ));

                let (phone_events,_)=tokio::sync::broadcast::channel::<crate::socket::WsEvent>(1024);
                let socket_commands:std::sync::Arc<tokio::sync::Mutex<Option<tokio::sync::mpsc::UnboundedSender<crate::socket::SocketCommand>>>>=Default::default();
                // 1) Real-time `zpw_ws` WebSocket loop for instant chat messages + VoIP events
                {
                    let s_ws = session.clone();
                    let cb = call_bridge.clone();
                    let gui_tx_ws = gui_tx.clone();
                    let ctx_ws = egui_ctx.clone();
                    let phone_bus=phone_events.clone();let commands=socket_commands.clone();
                    tokio::spawn(async move {
                        let mut ws_rx: Option<
                            tokio::sync::mpsc::UnboundedReceiver<crate::socket::WsEvent>,
                        > = None;
                        let mut ws_sek = String::new();
                        loop {
                            let s_snap = s_ws.lock().await.clone();
                            if s_snap.login.is_some() {
                                let cur_sek = s_snap.zpw_sek.clone().unwrap_or_default();
                                if !cur_sek.is_empty() && (ws_rx.is_none() || ws_sek != cur_sek) {
                                    ws_sek = cur_sek;
                                    let (receiver,sender)=crate::socket::spawn_with_commands(s_snap.clone());
                                    *commands.lock().await=Some(sender);ws_rx=Some(receiver);
                                }
                                if let Some(rx) = ws_rx.as_mut() {
                                    match tokio::time::timeout(
                                        Duration::from_millis(1500),
                                        rx.recv(),
                                    )
                                    .await
                                    {
                                        Ok(Some(ev)) => {
                                            if let Some(login)=&s_snap.login{crate::read_sync::capture(&login.uin,&ev.payload);}
                                            if matches!(ev.cmd,590..=592)||ev.is_voip_ish(){let _=phone_bus.send(ev.clone());}
                                            let data_node = ev
                                                .payload
                                                .get("data")
                                                .unwrap_or(&ev.payload);
                                            for voip_ev in
                                                crate::call::extract_voip_controls(data_node)
                                            {
                                                cb.handle_control_event(voip_ev);
                                            }
                                            if ev.is_chat_ish() {
                                                let mut ws_threads = Vec::new();
                                                if let Some(li) = s_snap.login.as_ref() {
                                                    if !li.send2me_id.is_empty() {
                                                        ws_threads.push(Thread {
                                                            id: li.send2me_id.clone(),
                                                            name: "Cloud của tôi (Lưu trữ)"
                                                                .into(),
                                                            preview: String::new(),
                                                            time: String::new(),
                                                            avatar: None,
                                                            is_group: false,
                                                            messages: Vec::new(),
                                                        });
                                                    }
                                                }
                                                crate::chat::merge_previews(
                                                    &mut ws_threads,
                                                    &ev.payload,
                                                );
                                                ws_threads.retain(|t| !t.messages.is_empty());
                                                if !ws_threads.is_empty() {
                                                    crate::chat::resolve_thread_names(
                                                        &s_snap,
                                                        &mut ws_threads,
                                                    )
                                                    .await;
                                                    let _ = gui_tx_ws.send(
                                                        GuiEvent::ThreadsUpdated(ws_threads),
                                                    );
                                                    ctx_ws.request_repaint();
                                                }
                                            }
                                        }
                                        Ok(None) => {
                                            ws_rx = None;
                                            tokio::time::sleep(Duration::from_secs(2)).await;
                                        }
                                        Err(_) => {}
                                    }
                                } else {
                                    tokio::time::sleep(Duration::from_secs(2)).await;
                                }
                            } else {
                                ws_rx = None;
                                ws_sek.clear();
                                tokio::time::sleep(Duration::from_secs(3)).await;
                            }
                        }
                    });
                }

                // 2) Background HTTP long-poll fallback for VoIP control events (`lp_control`)
                {
                    let s_ctrl = session.clone();
                    let cps = ctrl_poll_state.clone();
                    let cb = call_bridge.clone();
                    let phone_bus=phone_events.clone();
                    tokio::spawn(async move {
                        loop {
                            let s_snap = s_ctrl.lock().await.clone();
                            if s_snap.login.is_some() {
                                let voip_res = {
                                    let mut st = cps.lock().await;
                                    crate::call::poll_all_controls(&s_snap, &mut st).await
                                };
                                if let Ok((events,payload)) = voip_res {
                                    if !payload.is_null(){
                                        let _=phone_bus.send(crate::socket::WsEvent{cmd:crate::socket::CMD_CTRL_PULL_CTRL,sub_cmd:0,version:1,payload});
                                    }
                                    for ev in events {
                                        cb.handle_control_event(ev);
                                    }
                                } else {
                                    tokio::time::sleep(Duration::from_secs(5)).await;
                                }
                            } else {
                                tokio::time::sleep(Duration::from_secs(3)).await;
                            }
                        }
                    });
                }

                let image_slots=image_slots().clone();
                let mut current_qr_task: Option<tokio::task::JoinHandle<()>> = None;
                let mut history_task: Option<tokio::task::JoinHandle<()>> = None;
                let mut phone_task:Option<tokio::task::JoinHandle<()>>=None;
                let mut phone_cancel:Option<tokio::sync::watch::Sender<bool>>=None;

                let mut known_threads = None::<Vec<(String,String,bool)>>;
                let mut poll_timer=tokio::time::interval(Duration::from_millis(1200));
                let mut mute_timer=tokio::time::interval(Duration::from_secs(30));
                mute_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                let mute_slot=std::sync::Arc::new(tokio::sync::Mutex::new(()));
                poll_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                let last_poll_batch=std::sync::Arc::new(std::sync::Mutex::new(memory::PollBatch::default()));
                loop {
                    let cmd = tokio::select! {
                        command=cmd_rx.recv() => match command {Some(cmd)=>cmd,None=>break},
                        _=mute_timer.tick()=>WorkerCmd::RefreshMute,
                        _=poll_timer.tick()=>match known_threads.as_ref() {
                            Some(threads)=>WorkerCmd::PollMessages{known_threads:threads.clone()},
                            None=>continue,
                        }
                    };
                    match cmd {
                        WorkerCmd::MarkSeen{id,is_group,msg,receipt}=>{
                            let s=session.lock().await.clone();let tx=gui_tx.clone();let ctx=egui_ctx.clone();
                            tokio::spawn(async move{
                                let owner=s.login.as_ref().map(|l|l.uin.clone()).unwrap_or_default();
                                let ok=crate::read_sync::send(&s,&id,is_group,&msg,&receipt).await.is_ok();
                                let _=tx.send(GuiEvent::SeenResult{owner,id,msg,ok});ctx.request_repaint();
                            });
                        }
                        cmd @ (WorkerCmd::RefreshMute|WorkerCmd::SetMute{..})=>{
                            let s=session.lock().await.clone();
                            let Some(owner)=s.login.as_ref().map(|l|l.uin.clone()) else{continue;};
                            let tx=gui_tx.clone();let ctx=egui_ctx.clone();let slot=mute_slot.clone();
                            tokio::spawn(async move{
                                let _guard=if matches!(&cmd,WorkerCmd::RefreshMute){match slot.try_lock(){Ok(guard)=>guard,Err(_)=>return}}else{slot.lock().await};
                                let is_change=matches!(&cmd,WorkerCmd::SetMute{..});
                                let result=async{
                                    if let WorkerCmd::SetMute{id,is_group,muted}=cmd {crate::mute::set(&s,&id,is_group,muted).await?;}
                                    crate::mute::fetch(&s).await
                                }.await.map_err(|_|"Không đồng bộ được thông báo".into());
                                let _=tx.send(GuiEvent::MuteSnapshot{owner,result,requested:is_change});ctx.request_repaint();
                            });
                        }
                        WorkerCmd::PreviewDocument{id,url,ext}=>{
                            let s=session.lock().await.clone();let tx=gui_tx.clone();let ctx=egui_ctx.clone();
                            tokio::spawn(async move{
                                static SLOT:tokio::sync::Semaphore=tokio::sync::Semaphore::const_new(1);
                                let result=async {
                                    let _permit=SLOT.try_acquire()?;
                                    tokio::time::timeout(Duration::from_secs(45),crate::document_preview::read(&s.http,&url,&ext)).await?
                                }.await.map_err(|_:anyhow::Error|"Không thể xem trước tài liệu. Tệp có thể hết hạn, quá 10 MB hoặc không đọc được.".to_string());
                                let _=tx.send(GuiEvent::DocumentReady{id,result});ctx.request_repaint();
                            });
                        }
                        WorkerCmd::UpdatePollThreads { known_threads: updated } => {
                            known_threads=Some(updated);
                        }
                        WorkerCmd::RefreshAliases => {
                            let s=session.lock().await.clone();let tx=gui_tx.clone();let ctx=egui_ctx.clone();
                            tokio::spawn(async move {
                                let owner=s.login.as_ref().map(|u|u.uin.clone()).unwrap_or_default();
                                let result=crate::nicknames::fetch(&s).await.map_err(|e|e.to_string());
                                if let Ok(aliases)=&result {let _=crate::nicknames::save(&owner,aliases);}
                                let _=tx.send(GuiEvent::AliasesUpdated {owner,result});ctx.request_repaint();
                            });
                        }

                        WorkerCmd::ReadClipboard {thread_id,fallback} => {
                            let tx=gui_tx.clone();let ctx=egui_ctx.clone();
                            tokio::task::spawn_blocking(move || {
                                let result=crate::clipboard::read(fallback).map_err(|e|e.to_string());
                                #[cfg(target_os="windows")]
                                let result=if let Some((path,_,_,_))=read_clipboard_image_to_png() {
                                    let image=std::fs::read(&path).map_err(anyhow::Error::from).and_then(|bytes|crate::clipboard::prepare_image(&bytes));
                                    let _=std::fs::remove_file(path);image.map(crate::clipboard::Contents::Image).map_err(|e|e.to_string())
                                }else{result};
                                let _=tx.send(GuiEvent::ClipboardReady {thread_id,result});ctx.request_repaint();
                            });
                        }
                        WorkerCmd::SendClipboardAttachments {to_id,is_group,caption,files} => {
                            static SENDING:std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(false);
                            let Some(guard)=memory::WorkGuard::claim(&SENDING)else{
                                let _=gui_tx.send(GuiEvent::AttachmentBatchFailed{thread_id:to_id,caption,files});
                                let _=gui_tx.send(GuiEvent::StatusUpdate("Đang gửi tệp; hãy chờ lượt hiện tại hoàn tất.".into()));continue;
                            };
                            let shared=session.clone();let tx=gui_tx.clone();let ctx=egui_ctx.clone();
                            let _=tx.send(GuiEvent::AttachmentUploading);ctx.request_repaint();
                            tokio::spawn(async move {
                                let _guard=guard;
                                let s=shared.lock().await.clone();
                                let is_photo=|f:&crate::clipboard::Attachment|f.path.extension().and_then(|e|e.to_str()).is_some_and(|e|matches!(e.to_ascii_lowercase().as_str(),"png"|"jpg"|"jpeg"|"webp"|"bmp"));
                                let total=files.iter().filter(|f|is_photo(f)).count();
                                let album_id=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis().to_string();
                                let mut photo_index=0;
                                let mut files=files;
                                if total>=2{files.sort_by_key(|f|!is_photo(f));}
                                let batch_total=files.len();
                                let mut batch_index=0;
                                let mut files = files.into_iter();
                                let mut caption = caption;
                                while let Some(file) = files.next() {
                                    batch_index+=1;
                                    let _=tx.send(GuiEvent::StatusUpdate(format!("Đang gửi tệp {batch_index}/{batch_total}…")));ctx.request_repaint();
                                    let album=if total>=2 && is_photo(&file){let i=photo_index;photo_index+=1;Some((album_id.as_str(),i,total))}else{None};
                                    let result=crate::chat::send_attachment_album(&s,&to_id,is_group,&file.path,&caption,album).await;
                                    match result {
                                        Ok((_,msg))=>{
                                            caption.clear();
                                            let _=tx.send(GuiEvent::AttachmentSent {thread_id:to_id.clone(),msg});
                                        }
                                        Err(error)=>{
                                            let name = file.path.file_name().and_then(|n| n.to_str()).unwrap_or("tệp");
                                            let detail = match error.downcast_ref::<reqwest::Error>() {
                                                Some(_) => "Kết nối bị gián đoạn. Kiểm tra hội thoại trước khi gửi lại.".into(),
                                                None => error.to_string(),
                                            };
                                            let _=tx.send(GuiEvent::SendFailed {thread_id:to_id.clone(),text:String::new(),error:format!("{name}: {detail}")});
                                            let _=tx.send(GuiEvent::AttachmentBatchFailed {
                                                thread_id:to_id.clone(), caption,
                                                files:std::iter::once(file).chain(files).collect(),
                                            });
                                            ctx.request_repaint();
                                            break;
                                        }
                                    }
                                    ctx.request_repaint();
                                }
                                let _=tx.send(GuiEvent::AttachmentBatchDone);ctx.request_repaint();
                            });
                        }

                        WorkerCmd::CheckCallSupport => {
                            let tx=gui_tx.clone();let ctx=egui_ctx.clone();
                            tokio::task::spawn_blocking(move || {let report=crate::call_support::CallSupport::inspect();let _=tx.send(GuiEvent::CallSupportReady(report));ctx.request_repaint();});
                        }

                        WorkerCmd::CancelHistory => {
                            if let Some(cancel)=phone_cancel.take(){let _=cancel.send(true);}
                            if let Some(task)=history_task.take() {task.abort();}
                            let _=gui_tx.send(GuiEvent::HistoryFinished("Đã dừng tải; các tin nhắn đã tải được giữ lại.".into()));
                            egui_ctx.request_repaint();
                        }
                        WorkerCmd::SyncPhone => {
                            if let Some(task)=history_task.take(){task.abort();}
                            if phone_task.as_ref().is_some_and(|task|!task.is_finished()) {continue;}
                            let Some(commands)=socket_commands.lock().await.clone() else {
                                let _=gui_tx.send(GuiEvent::HistoryFinished("Kết nối thời gian thực chưa sẵn sàng; hãy thử đồng bộ lại sau vài giây.".into()));continue;
                            };
                            let s=session.lock().await.clone();let rx=phone_events.subscribe();let tx=gui_tx.clone();let ctx=egui_ctx.clone();
                            let (cancel_tx,cancel_rx)=tokio::sync::watch::channel(false);phone_cancel=Some(cancel_tx);
                            phone_task=Some(tokio::spawn(async move {
                                let mut notify=|update| {
                                    let event=match update {crate::phone_sync::Update::Status(status)=>GuiEvent::HistoryStatus(status),crate::phone_sync::Update::Threads(threads)=>GuiEvent::HistoryUpdated(threads)};
                                    let _=tx.send(event);ctx.request_repaint();
                                };
                                let result=crate::phone_sync::run(s,commands,rx,cancel_rx,notify).await;
                                let status=result.unwrap_or_else(|error|format!("Đồng bộ Android chưa xong: {error}"));
                                let _=tx.send(GuiEvent::HistoryFinished(status));ctx.request_repaint();
                            }));
                        }
                        WorkerCmd::SyncHistory => {
                            if phone_task.as_ref().is_some_and(|task|!task.is_finished()) {continue;}
                            if let Some(task)=history_task.take() {task.abort();}
                            let shared=session.clone(); let tx=gui_tx.clone(); let ctx=egui_ctx.clone();
                            history_task=Some(tokio::spawn(async move {
                                let s=shared.lock().await.clone();
                                let Some(owner)=s.login.as_ref().map(|l|l.uin.clone()) else {return;};
                                let _=tx.send(GuiEvent::HistoryStatus("Đang tải lịch sử có trên máy chủ Zalo…".into()));ctx.request_repaint();
                                let Ok(mut threads)=crate::chat::get_friends(&s).await else {
                                    let _=tx.send(GuiEvent::HistoryFinished("Chưa tải được danh sách hội thoại; mở lại ứng dụng để thử lại.".into()));return;
                                };
                                if let Ok(previews)=crate::chat::get_last_msgs(&s,&[]).await {crate::chat::merge_previews(&mut threads,&previews);}
                                let _=tx.send(GuiEvent::HistoryUpdated(threads.clone()));ctx.request_repaint();
                                let cloud=s.login.as_ref().map(|l|l.send2me_id.as_str()).unwrap_or("");
                                let ids:Vec<String>=threads.iter().filter(|t|t.is_group||t.id==cloud).map(|t|t.id.clone()).collect();
                                let mut added=0usize;let mut failed=0usize;
                                for (index,id) in ids.iter().enumerate() {
                                    if shared.lock().await.login.as_ref().map(|l|l.uin.as_str())!=Some(owner.as_str()) {return;}
                                    let Some(thread)=threads.iter_mut().find(|t|t.id==*id) else {continue;};
                                    let _=tx.send(GuiEvent::HistoryStatus(format!("Đang tải lịch sử máy chủ: {}/{} hội thoại",index+1,ids.len())));ctx.request_repaint();
                                    match crate::sync_history::backfill_thread(&s,thread,|count| {
                                        let _=tx.send(GuiEvent::HistoryStatus(format!("Lịch sử máy chủ: {}/{} hội thoại • {count} tin nhắn đã tải trong hội thoại này",index+1,ids.len())));ctx.request_repaint();
                                    }).await {
                                        Ok(n)=>added+=n,Err(_)=>failed+=1,
                                    }
                                    if shared.lock().await.login.as_ref().map(|l|l.uin.as_str())!=Some(owner.as_str()) {return;}
                                    if let Ok(mut store)=crate::store::MessageStore::open("zalo_history.db") {let _=crate::store::persist_threads(&mut store,std::slice::from_ref(thread));}
                                    let _=tx.send(GuiEvent::HistoryUpdated(vec![thread.clone()]));ctx.request_repaint();
                                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                                }
                                let _=tx.send(GuiEvent::HistoryFinished(format!("Đã tải {added} tin lịch sử máy chủ; {failed} hội thoại chưa tải được. Chưa có đồng bộ trực tiếp từ điện thoại.")));ctx.request_repaint();
                            }));
                        }
                        WorkerCmd::Logout => {
                            crate::account_storage::request_logout();
                            let _=gui_tx.send(GuiEvent::LoggedOut);egui_ctx.request_repaint();
                        }
                        WorkerCmd::RequestQr => {
                            if let Some(task)=current_qr_task.take(){task.abort();}
                            let mut local=session.lock().await.clone();local.logout();
                            let tx=gui_tx.clone();let ctx=egui_ctx.clone();
                            current_qr_task=Some(tokio::spawn(async move {
                                let result: anyhow::Result<()>=async {
                                    let q=crate::qr::request_qr(&local,"vi").await?;
                                    let payload=q.payload().ok_or_else(||anyhow::anyhow!("Máy chủ không trả mã QR"))?;
                                    let code=qrcode::QrCode::new(payload.as_bytes())?;
                                    let w=code.width();let total=w+8;let mut pixels=Vec::with_capacity(total*total*4);
                                    for y in 0..total {for x in 0..total {
                                        let dark=x>=4&&x<w+4&&y>=4&&y<w+4&&code[(x-4,y-4)]==qrcode::Color::Dark;
                                        pixels.extend_from_slice(if dark {&[15,23,42,255]}else{&[255,255,255,255]});
                                    }}
                                    let image=egui::ColorImage::from_rgba_unmultiplied([total,total],&pixels);
                                    let _=tx.send(GuiEvent::QrReady{qr_login:q.clone(),qr_image:image});ctx.request_repaint();
                                    let scanned=crate::qr::wait_for_scan(&local,&q).await?;
                                    let name=scanned.get("display_name").and_then(|v|v.as_str()).unwrap_or("Người dùng Zalo").to_owned();
                                    let _=tx.send(GuiEvent::QrScanned{name});ctx.request_repaint();
                                    let response=crate::qr::confirm(&local,&q).await?;
                                    if let Some(sek)=crate::qr::extract_zpw_sek(&response){local.set_zpw_sek(sek);}
                                    if let Some(data)=response.get("data"){crate::login::apply_login_config(&mut local,data);}
                                    let info=crate::login::get_login_info(&local).await?;
                                    if let Some(data)=info.get("data"){crate::login::apply_login_config(&mut local,data);local.apply_server_info(data);}
                                    let _=local.sync_profile_me().await;
                                    crate::account_storage::stage_login(&local)?;
                                    let _=tx.send(GuiEvent::RestartForLogin);ctx.request_repaint();Ok(())
                                }.await;
                                if let Err(error)=result{let _=tx.send(GuiEvent::LoginFailed(login_error_message(&error)));ctx.request_repaint();}
                            }));
                        }
                        WorkerCmd::RefreshThreads => {
                            static REFRESHING:std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(false);
                            let Some(refresh_guard)=memory::WorkGuard::claim(&REFRESHING) else{continue;};
                            let session_clone = session.clone();
                            let poll_clone = poll_state.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let _guard=refresh_guard;
                                let mut s = session_clone.lock().await.clone();
                                if s.login.is_some() {
                                    if !s.validate_session().await {
                                        let _ = std::fs::remove_file("session.json");
                                        {
                                            let mut sl = session_clone.lock().await;
                                            sl.logout();
                                        }
                                        let _ = gui_tx_clone.send(GuiEvent::SessionExpired(
                                            "Phiên đăng nhập (zpw_sek) đã hết hạn trên máy chủ Zalo"
                                                .into(),
                                        ));
                                        ctx_clone.request_repaint();
                                        if let Some(tx) = WORKER_TX.get() {
                                            let _ = tx.send(WorkerCmd::RequestQr);
                                        }
                                        return;
                                    }
                                    if let Some((uid, name)) = s.sync_profile_me().await {
                                        {
                                            let mut sl = session_clone.lock().await;
                                            if let Some(ref mut li) = sl.login {
                                                li.uin = uid.clone();
                                                if !name.is_empty() {
                                                    li.display_name = name.clone();
                                                }
                                            }
                                            let _ = sl.save_to_file("session.json");
                                        }
                                        let u_ava = s
                                            .login
                                            .as_ref()
                                            .map(|l| l.avatar.clone())
                                            .filter(|a| !a.is_empty());
                                        let _ = gui_tx_clone.send(GuiEvent::LoginSuccess {
                                            name,
                                            uin: uid,
                                            avatar: u_ava,
                                        });
                                    }
                                    let mut list=match crate::chat::get_friends(&s).await {
                                        Ok(list)=>list,
                                        Err(_)=>{let _=gui_tx_clone.send(GuiEvent::StatusUpdate("Chưa kết nối được Zalo. Giữ nguyên lịch sử; hãy thử làm mới khi mạng ổn định.".into()));ctx_clone.request_repaint();return;}
                                    };
                                    crate::store::load_history_into_threads(
                                        "zalo_history.db",
                                        &mut list,
                                        200,
                                    );
                                    {
                                        let mut ps = poll_clone.lock().await;
                                        let _ =
                                            crate::chat::poll_new_messages(&s, &mut ps, &mut list)
                                                .await;
                                    }
                                    let _ = gui_tx_clone.send(GuiEvent::ThreadsUpdated(list));
                                    ctx_clone.request_repaint();
                                }
                            });
                        }
                        WorkerCmd::PollMessages { known_threads } => {
                            static IS_POLLING: std::sync::atomic::AtomicBool =
                                std::sync::atomic::AtomicBool::new(false);
                            let Some(poll_guard)=memory::WorkGuard::claim(&IS_POLLING) else{continue;};

                            let session_clone = session.clone();
                            let poll_clone = poll_state.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            let previous=last_poll_batch.clone();
                            tokio::spawn(async move {
                                let _guard=poll_guard;
                                let s = session_clone.lock().await.clone();
                                if s.login.is_some() {
                                    let mut temp_threads: Vec<Thread> = known_threads
                                        .into_iter()
                                        .map(|(id, name, is_group)| Thread {
                                            id,
                                            name,
                                            preview: String::new(),
                                            time: String::new(),
                                            avatar: None,
                                            is_group,
                                            messages: Vec::new(),
                                        })
                                        .collect();

                                    let mut poll_err: Option<String> = None;
                                    for _ in 0..3 {
                                        let poll_res = {
                                            let mut ps = poll_clone.lock().await;
                                            crate::chat::get_chat_from_polling(&s, &mut ps).await
                                        };
                                        match poll_res {
                                            Ok(lp_resp) => {
                                                crate::chat::merge_previews(
                                                    &mut temp_threads,
                                                    &lp_resp,
                                                );
                                                let data_node =
                                                    lp_resp.get("data").unwrap_or(&lp_resp);
                                                let more = data_node
                                                    .get("more")
                                                    .and_then(serde_json::Value::as_i64)
                                                    .unwrap_or(0);
                                                let has_reset = data_node
                                                    .get("resetLastActionId")
                                                    .and_then(serde_json::Value::as_str)
                                                    .map(|r| r != "0" && !r.is_empty())
                                                    .unwrap_or(false);
                                                if more == 0 && !has_reset {
                                                    break;
                                                }
                                            }
                                            Err(e) => {
                                                poll_err = Some(e.to_string());
                                                break;
                                            }
                                        }
                                    }

                                    if let Some(err_s) = poll_err {
                                        if is_session_expired_error(&err_s) {
                                            let _ = std::fs::remove_file("session.json");
                                            {
                                                let mut sl = session_clone.lock().await;
                                                sl.logout();
                                            }
                                            let _ = gui_tx_clone.send(GuiEvent::SessionExpired(
                                                "Phiên đăng nhập (zpw_sek) đã hết hạn".into(),
                                            ));
                                            ctx_clone.request_repaint();
                                            if let Some(tx) = WORKER_TX.get() {
                                                let _ = tx.send(WorkerCmd::RequestQr);
                                            }
                                        }
                                    } else {
                                        temp_threads.retain(|t| !t.messages.is_empty());
                                        if !temp_threads.is_empty() {
                                            crate::chat::resolve_thread_names(
                                                &s,
                                                &mut temp_threads,
                                            )
                                            .await;
                                            let changed=previous.lock().map(|mut batch|batch.changed(&temp_threads)).unwrap_or(true);
                                            if changed {
                                                let _ = gui_tx_clone.send(GuiEvent::ThreadsUpdated(temp_threads));
                                                ctx_clone.request_repaint();
                                            }
                                        }
                                    }
                                }

                            });
                        }
                        WorkerCmd::LoadGroupHistory { group_id, is_group } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                if s.login.is_some() {
                                    let is_send2me = s
                                        .login
                                        .as_ref()
                                        .map(|l| !l.send2me_id.is_empty() && l.send2me_id == group_id)
                                        .unwrap_or(false);
                                    let t = Thread {
                                        id: group_id.clone(),
                                        name: String::new(),
                                        preview: String::new(),
                                        time: String::new(),
                                        avatar: None,
                                        is_group: is_group && !is_send2me,
                                        messages: Vec::new(),
                                    };
                                    let mut t_list = vec![t];
                                    crate::store::load_history_into_threads(
                                        "zalo_history.db",
                                        &mut t_list,
                                        500,
                                    );
                                    let Some(mut t) =
                                        t_list.into_iter().find(|x| x.id == group_id)
                                    else {
                                        return;
                                    };
                                    if is_group && !is_send2me {
                                        if let Ok(resp) =
                                            crate::chat::get_group_history(&s, &group_id, 50).await
                                        {
                                            crate::chat::merge_group_history(&mut t, &resp);
                                        }
                                    }
                                    if is_group || is_send2me {
                                        if let Ok(cm_resp) = crate::chat::get_cloud_messages(
                                            &s,
                                            &group_id,
                                            "0",
                                            false,
                                            50,
                                        )
                                        .await
                                        {
                                            crate::chat::merge_group_history(&mut t, &cm_resp);
                                        }
                                        if let Ok(cm_old) = crate::chat::get_cloud_messages(
                                            &s,
                                            &group_id,
                                            "",
                                            true,
                                            50,
                                        )
                                        .await
                                        {
                                            crate::chat::merge_group_history(&mut t, &cm_old);
                                        }
                                    }
                                    if !t.messages.is_empty() {
                                        let cnt = t.messages.len();
                                        let _ = gui_tx_clone.send(GuiEvent::ThreadsUpdated(vec![t]));
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Đã đồng bộ {cnt} tin nhắn lịch sử"
                                        )));
                                        ctx_clone.request_repaint();
                                    }
                                }
                            });
                        }
                        WorkerCmd::SendMessage {
                            to_id,
                            text,
                            is_group,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                if let Some(found_url) = crate::chat::extract_first_url(&text) {
                                    let meta = crate::chat::parse_link_metadata(&s, &found_url)
                                        .await
                                        .unwrap_or_else(|_| crate::chat::LinkMetadata {
                                            url: found_url.clone(),
                                            title: found_url.clone(),
                                            desc: String::new(),
                                            thumb: String::new(),
                                            src: "Liên kết".into(),
                                        });
                                    let _ =
                                        gui_tx_clone.send(GuiEvent::LinkPreviewReady(meta.clone()));
                                    match crate::chat::send_link_message(
                                        &s, &to_id, &text, &meta, is_group,
                                    )
                                    .await
                                    {
                                        Ok(resp) => {
                                            let msg_id = extract_msg_id(&resp);
                                            let now = crate::ui::clock();
                                            let final_id = if msg_id.is_empty() {
                                                format!("out_{}", crate::login::unix_now())
                                            } else {
                                                msg_id
                                            };
                                            let msg = ChatMessage {
                                                id: final_id,
                                                sender: "Tôi".into(),
                                                text,
                                                time: now,
                                                is_outgoing: true,
                                                ts: (crate::login::unix_now() * 1000) as i64,
                                                link_url: Some(meta.url),
                                                link_title: if meta.title.is_empty() {
                                                    None
                                                } else {
                                                    Some(meta.title)
                                                },
                                                link_desc: if meta.desc.is_empty() {
                                                    None
                                                } else {
                                                    Some(meta.desc)
                                                },
                                                link_thumb: if meta.thumb.is_empty() {
                                                    None
                                                } else {
                                                    Some(meta.thumb)
                                                },
                                                link_src: if meta.src.is_empty() {
                                                    None
                                                } else {
                                                    Some(meta.src)
                                                },
                                                ..Default::default()
                                            };
                                            let _ = gui_tx_clone.send(GuiEvent::AttachmentSent {
                                                thread_id: to_id,
                                                msg,
                                            });
                                            ctx_clone.request_repaint();
                                            return;
                                        }
                                        Err(e) => {
                                            let err_s = e.to_string();
                                            crate::logger::log_error("gui::send_link", &err_s);
                                            let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                                thread_id: to_id,
                                                text,
                                                error: err_s,
                                            });
                                            ctx_clone.request_repaint();
                                            return;
                                        }
                                    }
                                }

                                let res = if is_group {
                                    crate::chat::send_group_message(&s, &to_id, &text).await
                                } else {
                                    crate::chat::send_message(&s, &to_id, &text).await
                                };
                                match res {
                                    Ok(resp) => {
                                        let msg_id = extract_msg_id(&resp);
                                        let _ = gui_tx_clone.send(GuiEvent::MessageSent {
                                            thread_id: to_id,
                                            text,
                                            msg_id,
                                        });
                                        ctx_clone.request_repaint();
                                    }
                                    Err(e) => {
                                        let err_s = e.to_string();
                                        crate::logger::log_error("gui::send_message", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                            thread_id: to_id,
                                            text,
                                            error: err_s.clone(),
                                        });
                                        if is_session_expired_error(&err_s) {
                                            let _ = std::fs::remove_file("session.json");
                                            {
                                                let mut sl = session_clone.lock().await;
                                                sl.logout();
                                            }
                                            let _ = gui_tx_clone.send(GuiEvent::SessionExpired(
                                                "Không thể gửi vì phiên zpw_sek đã hết hạn".into(),
                                            ));
                                            if let Some(tx) = WORKER_TX.get() {
                                                let _ = tx.send(WorkerCmd::RequestQr);
                                            }
                                        }
                                        ctx_clone.request_repaint();
                                    }
                                }
                            });
                        }
                        WorkerCmd::SendQuote {
                            to_id,
                            text,
                            quoted,
                            is_group,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                match crate::chat::send_quote_message(
                                    &s, &to_id, &text, &quoted, is_group,
                                )
                                .await
                                {
                                    Ok(resp) => {
                                        let _ = gui_tx_clone.send(GuiEvent::QuoteSent {
                                            thread_id: to_id,
                                            text,
                                            msg_id: extract_msg_id(&resp),
                                            quoted,
                                        });
                                    }
                                    Err(e) => {
                                        let err_s = e.to_string();
                                        crate::logger::log_error("gui::send_quote", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                            thread_id: to_id,
                                            text,
                                            error: err_s,
                                        });
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::Forward {
                            target_id,
                            target_is_group,
                            msg,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let res = crate::chat::forward_message(
                                    &s,
                                    &target_id,
                                    target_is_group,
                                    &msg,
                                )
                                .await;
                                match res {
                                    Ok(resp) if resp_error_code(&resp).is_none() => {
                                        let msg_id = extract_msg_id(&resp);
                                        if let Some(sid) = msg.sticker_id.filter(|v| *v > 0) {
                                            let _ = gui_tx_clone.send(GuiEvent::StickerSent {
                                                thread_id: target_id,
                                                msg_id,
                                                sticker_id: sid,
                                                cate_id: msg.sticker_cate_id.unwrap_or(0),
                                                sticker_type: msg.sticker_type.unwrap_or(7),
                                            });
                                        } else {
                                            let _ = gui_tx_clone.send(GuiEvent::MessageSent {
                                                thread_id: target_id,
                                                text: msg.text.clone(),
                                                msg_id,
                                            });
                                        }
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(
                                            "Đã chuyển tiếp tin nhắn".into(),
                                        ));
                                    }
                                    Ok(resp) => {
                                        let err_s = format!(
                                            "server error {}",
                                            resp_error_code(&resp).unwrap_or(0)
                                        );
                                        crate::logger::log_error("gui::forward", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Chuyển tiếp thất bại: {err_s}"
                                        )));
                                    }
                                    Err(e) => {
                                        crate::logger::log_error("gui::forward", &e.to_string());
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Chuyển tiếp thất bại: {e}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::React {
                            to_id,
                            is_group,
                            msg,
                            reaction,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let res = crate::chat::send_reaction(
                                    &s, &to_id, is_group, &msg, &reaction,
                                )
                                .await;
                                match res {
                                    Ok(resp) if resp_error_code(&resp).is_none() => {
                                        let _ = gui_tx_clone.send(GuiEvent::Reacted {
                                            thread_id: to_id,
                                            msg_id: msg.id.clone(),
                                            ts: msg.ts,
                                            reaction,
                                        });
                                    }
                                    Ok(resp) => {
                                        let err_s = format!(
                                            "server error {}",
                                            resp_error_code(&resp).unwrap_or(0)
                                        );
                                        crate::logger::log_error("gui::react", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Thả cảm xúc thất bại: {err_s}"
                                        )));
                                    }
                                    Err(e) => {
                                        crate::logger::log_error("gui::react", &e.to_string());
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Thả cảm xúc thất bại: {e}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::DeleteForMe {
                            to_id,
                            is_group,
                            msg,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let local_only = msg.id.is_empty()
                                    || msg.id.starts_with("out_")
                                    || msg.id.starts_with("local_");
                                let res: anyhow::Result<serde_json::Value> = if local_only {
                                    Ok(serde_json::json!({}))
                                } else {
                                    crate::chat::delete_message_for_me(&s, &to_id, is_group, &msg)
                                        .await
                                };
                                match res {
                                    Ok(resp) if resp_error_code(&resp).is_none() => {
                                        let (tid, mid, ts) =
                                            (to_id.clone(), msg.id.clone(), msg.ts);
                                        let _ = tokio::task::spawn_blocking(move || {
                                            if let Ok(mut store) =
                                                crate::store::MessageStore::open("zalo_history.db")
                                            {
                                                let _ = store.delete_message(&tid, &mid, ts);
                                            }
                                        })
                                        .await;
                                        let _ = gui_tx_clone.send(GuiEvent::MessageDeleted {
                                            thread_id: to_id,
                                            msg_id: msg.id.clone(),
                                            ts: msg.ts,
                                        });
                                    }
                                    Ok(resp) => {
                                        let err_s = format!(
                                            "server error {}",
                                            resp_error_code(&resp).unwrap_or(0)
                                        );
                                        crate::logger::log_error("gui::delete", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Xóa tin nhắn thất bại: {err_s}"
                                        )));
                                    }
                                    Err(e) => {
                                        crate::logger::log_error("gui::delete", &e.to_string());
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Xóa tin nhắn thất bại: {e}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::RecallMessage {
                            to_id,
                            is_group,
                            msg,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let local_only = msg.id.is_empty()
                                    || msg.id.starts_with("out_")
                                    || msg.id.starts_with("local_");
                                let res: anyhow::Result<serde_json::Value> = if local_only {
                                    Ok(serde_json::json!({}))
                                } else {
                                    crate::chat::recall_message(&s, &to_id, is_group, &msg).await
                                };
                                match res {
                                    Ok(resp) if resp_error_code(&resp).is_none() => {
                                        let _ = gui_tx_clone.send(GuiEvent::MessageRecalled {
                                            thread_id: to_id,
                                            msg_id: msg.id.clone(),
                                            ts: msg.ts,
                                        });
                                    }
                                    Ok(resp) => {
                                        let err_s = format!(
                                            "server error {}",
                                            resp_error_code(&resp).unwrap_or(0)
                                        );
                                        crate::logger::log_error("gui::recall", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Đã thu hồi cục bộ (Máy chủ: {err_s})"
                                        )));
                                    }
                                    Err(e) => {
                                        crate::logger::log_error("gui::recall", &e.to_string());
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Không thể thu hồi trên máy chủ: {e}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::SendSticker {
                            to_id,
                            sticker_id,
                            cate_id,
                            sticker_type,
                            is_group,
                        } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let res = crate::chat::send_sticker(
                                    &s,
                                    &to_id,
                                    sticker_id,
                                    cate_id,
                                    sticker_type,
                                    is_group,
                                )
                                .await;
                                match res {
                                    Ok(resp) => {
                                        let msg_id = resp
                                            .get("data")
                                            .and_then(|d| d.get("msgId"))
                                            .and_then(|v| match v {
                                                serde_json::Value::String(s) => Some(s.clone()),
                                                serde_json::Value::Number(n) => Some(n.to_string()),
                                                _ => None,
                                            })
                                            .unwrap_or_default();
                                        let _ = gui_tx_clone.send(GuiEvent::StickerSent {
                                            thread_id: to_id,
                                            msg_id,
                                            sticker_id,
                                            cate_id,
                                            sticker_type,
                                        });
                                        ctx_clone.request_repaint();
                                    }
                                    Err(e) => {
                                        let err_s = e.to_string();
                                        crate::logger::log_error("gui::send_sticker", &err_s);
                                        let _ = gui_tx_clone.send(GuiEvent::SendFailed {
                                            thread_id: to_id,
                                            text: String::new(),
                                            error: err_s.clone(),
                                        });
                                        if is_session_expired_error(&err_s) {
                                            let _ = std::fs::remove_file("session.json");
                                            {
                                                let mut sl = session_clone.lock().await;
                                                sl.logout();
                                            }
                                            let _ = gui_tx_clone.send(GuiEvent::SessionExpired(
                                                "Không thể gửi nhãn dán vì phiên zpw_sek đã hết hạn"
                                                    .into(),
                                            ));
                                            if let Some(tx) = WORKER_TX.get() {
                                                let _ = tx.send(WorkerCmd::RequestQr);
                                            }
                                        }
                                        ctx_clone.request_repaint();
                                    }
                                }
                            });
                        }
                        WorkerCmd::LoadInlineVideo {url} => {
                            let client=session.lock().await.http.clone();let tx=gui_tx.clone();let ctx=egui_ctx.clone();
                            tokio::spawn(async move {
                                let result=tokio::time::timeout(Duration::from_secs(120),crate::inline_video::download_video(&client,&url)).await;
                                match result {
                                    Ok(Ok(path))=>{let _=tx.send(GuiEvent::InlineVideoReady {url,path});},
                                    _=>{let _=tx.send(GuiEvent::InlineVideoFailed {url});},
                                }
                                ctx.request_repaint();
                            });
                        }
                        WorkerCmd::FetchStickerImage { key, url } => {
                            let slots=image_slots.clone();
                            static QUEUED:std::sync::OnceLock<std::sync::Arc<tokio::sync::Semaphore>>=std::sync::OnceLock::new();
                            let Ok(admission)=QUEUED.get_or_init(||std::sync::Arc::new(tokio::sync::Semaphore::new(24))).clone().try_acquire_owned()else{
                                let _=gui_tx.send(GuiEvent::ImageFailed{key});egui_ctx.request_repaint();continue;
                            };
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let _admission=admission;
                                // Hold admission through GUI consumption, bounding queued decoded pixels too.
                                let Ok(permit)=slots.acquire_owned().await else {return;};
                                let cache_dir = std::path::Path::new("stickers_cache");
                                let _ = std::fs::create_dir_all(cache_dir);
                                let cache_path = cache_dir.join(format!("{key}.png"));

                                let private_media=key.starts_with("thumb_");
                                let is_avatar=key.starts_with("ava_");
                                let cached=if private_media {None} else {std::fs::read(&cache_path).ok()};
                                let cached_from_disk=cached.is_some();
                                let bytes_opt = if let Some(disk_bytes) = cached {
                                    Some(disk_bytes)
                                } else if !url.starts_with("http://") && !url.starts_with("https://") {
                                    std::fs::read(&url).ok()
                                } else {
                                    let client = { session_clone.lock().await.clone().http };
                                    let request=crate::inline_video::media_response(&client,&url).await;
                                    if let Ok(resp) = request {
                                        if resp.status().is_success() {
                                            if let Ok(b) = crate::inline_video::read_image_bytes(resp).await {
                                                if b.len()>24*1024*1024 {let _=gui_tx_clone.send(GuiEvent::ImageFailed {key});ctx_clone.request_repaint();return;}
                                                let vec = b.to_vec();
                                                Some(vec)
                                            } else {
                                                None
                                            }
                                        } else {
                                            None
                                        }
                                    } else {
                                        None
                                    }
                                };

                                if let Some(bytes) = bytes_opt {
                                    let cache_path=cache_path.clone();let key_decode=key.clone();
                                    let decoded=tokio::task::spawn_blocking(move||->anyhow::Result<egui::ColorImage>{
                                        let dyn_img=crate::inline_video::decode_image(&bytes)?;
                                        if !private_media { let _=std::fs::write(&cache_path,&bytes); }
                                        let dyn_img=if private_media && !key_decode.starts_with("thumb_hd_") {dyn_img.thumbnail(640,640)} else if key_decode.starts_with("stk_"){dyn_img.thumbnail(256,256)}else {dyn_img};
                                        let rgba=if is_avatar {crate::avatar::prepare_avatar(&dyn_img)}else{dyn_img.to_rgba8()};
                                        let size =
                                            [rgba.width() as usize, rgba.height() as usize];
                                        let pixels = rgba.as_flat_samples();
                                        let color_img = egui::ColorImage::from_rgba_unmultiplied(
                                            size,
                                            pixels.as_slice(),
                                        );
                                        Ok(color_img)
                                    }).await;
                                    if let Ok(Ok(color_img))=decoded{
                                        let _ = gui_tx_clone.send(GuiEvent::StickerImageReady {
                                            key,
                                            image: color_img,
                                            _permit: permit,
                                        });
                                        ctx_clone.request_repaint();
                                        return;
                                    }
                                }
                                if cached_from_disk {let _=std::fs::remove_file(&cache_path);}
                                let _=gui_tx_clone.send(GuiEvent::ImageFailed {key});ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::FetchStickerStore => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                match crate::chat::fetch_sticker_store_packs(&s).await {
                                    Ok(packs) => {
                                        let _ = gui_tx_clone
                                            .send(GuiEvent::StickerStoreLoaded(packs));
                                    }
                                    Err(e) => {
                                        crate::logger::log_error(
                                            "gui::fetch_sticker_store",
                                            &e.to_string(),
                                        );
                                        let _ = gui_tx_clone
                                            .send(GuiEvent::StickerStoreLoaded(Vec::new()));
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Không tải được kho nhãn dán: {e}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::FetchStickerPack { cate_id, name } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                match crate::chat::fetch_sticker_pack_items(&s, cate_id, &name)
                                    .await
                                {
                                    Ok(items) => {
                                        let _ = gui_tx_clone.send(
                                            GuiEvent::StickerPackItemsLoaded {
                                                cate_id,
                                                name,
                                                items,
                                            },
                                        );
                                    }
                                    Err(e) => {
                                        crate::logger::log_error(
                                            "gui::fetch_sticker_pack",
                                            &e.to_string(),
                                        );
                                        let _=gui_tx_clone.send(GuiEvent::StickerPackFailed{cate_id});
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Không tải được bộ nhãn \"{name}\": {e}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::SearchStickers { keyword } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                match crate::chat::search_stickers_by_keyword(&s, &keyword).await {
                                    Ok(items) => {
                                        let _ = gui_tx_clone.send(GuiEvent::StickerSearchResults {
                                            keyword,
                                            items,
                                        });
                                        ctx_clone.request_repaint();
                                    }
                                    Err(e) => {
                                        crate::logger::log_error(
                                            "gui::search_stickers",
                                            &e.to_string(),
                                        );
                                        let _ = gui_tx_clone.send(GuiEvent::StickerSearchResults {
                                            keyword,
                                            items: Vec::new(),
                                        });
                                        ctx_clone.request_repaint();
                                    }
                                }
                            });
                        }
                        WorkerCmd::SuggestComposerStickers { keyword } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                let items = crate::chat::search_stickers_by_keyword(&s, &keyword)
                                    .await
                                    .unwrap_or_default();
                                let _ =
                                    gui_tx_clone.send(GuiEvent::ComposerStickerSuggestions {
                                        keyword,
                                        items,
                                    });
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::ParseLinkPreview { url } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                if let Ok(meta) = crate::chat::parse_link_metadata(&s, &url).await {
                                    let _ = gui_tx_clone.send(GuiEvent::LinkPreviewReady(meta));
                                    ctx_clone.request_repaint();
                                }
                            });
                        }
                        WorkerCmd::PickAttachments { to_id, images_only } => {
                            static PICKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                            let Some(guard) = memory::WorkGuard::claim(&PICKING) else { continue; };
                            let tx = gui_tx.clone();
                            let ctx = egui_ctx.clone();
                            tokio::task::spawn_blocking(move || {
                                let _guard = guard;
                                let files=pick_native_files(images_only);
                                if !files.is_empty() {
                                    let _ = tx.send(GuiEvent::PickedAttachments { thread_id: to_id, files });
                                    ctx.request_repaint();
                                }
                            });
                        }
                        WorkerCmd::StartCall {
                            partner_id,
                            partner_name,
                            partner_avatar,
                            is_video,
                            is_group,
                        } => {
                            let kind_label = if is_video { "Gọi video" } else { "Gọi thoại" };
                            call_bridge.make_call(
                                &partner_id,
                                &partner_name,
                                partner_avatar.as_deref(),
                                is_video,
                                is_group,
                            );
                            let status_msg = format!(
                                "📞 Đang khởi tạo {kind_label} trực tiếp (Pure-Rust) tới {partner_name} ({partner_id})…"
                            );
                            let _ = gui_tx.send(GuiEvent::StatusUpdate(status_msg));
                            egui_ctx.request_repaint();
                        }
                        WorkerCmd::AnswerCall { accept } => {
                            call_bridge.answer_call(accept);
                            egui_ctx.request_repaint();
                        }
                        WorkerCmd::SetCallMediaState {
                            is_on_mic,
                            is_on_cam,
                        } => {
                            call_bridge.set_media_state(is_on_mic, is_on_cam);
                            egui_ctx.request_repaint();
                        }
                        WorkerCmd::EndCall => {
                            call_bridge.end_call();
                            let _ = gui_tx.send(GuiEvent::CallStateChanged("free".into()));
                            let _ = gui_tx.send(GuiEvent::StatusUpdate(
                                "Đã kết thúc cuộc gọi".into(),
                            ));
                            egui_ctx.request_repaint();
                        }
                        WorkerCmd::CheckFriendStatus { user_id } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                if let Ok(status) =
                                    crate::chat::check_friendship_status(&s, &user_id).await
                                {
                                    let _ = gui_tx_clone
                                        .send(GuiEvent::FriendStatusChecked { user_id, status });
                                    ctx_clone.request_repaint();
                                }
                            });
                        }
                        WorkerCmd::AcceptFriend { user_id, user_name } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                match crate::chat::accept_friend_request(&s, &user_id).await {
                                    Ok(_) => {
                                        let _ = gui_tx_clone.send(GuiEvent::FriendStatusChecked {
                                            user_id,
                                            status: crate::chat::FriendshipStatus::Friend,
                                        });
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Đã đồng ý kết bạn với {user_name}!"
                                        )));
                                    }
                                    Err(e) => {
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Không thể đồng ý kết bạn với {user_name}: {e}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::RejectFriend { user_id, user_name } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                if crate::chat::reject_friend_request(&s, &user_id)
                                    .await
                                    .is_ok()
                                {
                                    let _ = gui_tx_clone.send(GuiEvent::FriendStatusChecked {
                                        user_id,
                                        status: crate::chat::FriendshipStatus::Stranger,
                                    });
                                    let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                        "Đã từ chối lời mời kết bạn của {user_name}."
                                    )));
                                    ctx_clone.request_repaint();
                                }
                            });
                        }
                        WorkerCmd::UndoFriend { user_id, user_name } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                if crate::chat::undo_friend_request(&s, &user_id).await.is_ok() {
                                    let _ = gui_tx_clone.send(GuiEvent::FriendStatusChecked {
                                        user_id,
                                        status: crate::chat::FriendshipStatus::Stranger,
                                    });
                                    let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                        "Đã hủy lời mời kết bạn tới {user_name}."
                                    )));
                                    ctx_clone.request_repaint();
                                }
                            });
                        }
                        WorkerCmd::AddFriend { user_id, user_name } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                // Check if there is an incoming request we can accept directly
                                if crate::chat::accept_friend_request(&s, &user_id).await.is_ok() {
                                    let _ = gui_tx_clone.send(GuiEvent::FriendStatusChecked {
                                        user_id,
                                        status: crate::chat::FriendshipStatus::Friend,
                                    });
                                    let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                        "Đã đồng ý kết bạn với {user_name}! Bạn có thể gọi lại ngay."
                                    )));
                                    ctx_clone.request_repaint();
                                    return;
                                }
                                match crate::chat::send_friend_request(
                                    &s,
                                    &user_id,
                                    "Xin chào, kết bạn với mình nhé!",
                                )
                                .await
                                {
                                    Ok(_) => {
                                        let _ = gui_tx_clone.send(GuiEvent::FriendStatusChecked {
                                            user_id: user_id.clone(),
                                            status: crate::chat::FriendshipStatus::OutgoingPending,
                                        });
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Đã gửi lời mời kết bạn tới {user_name} ({user_id})."
                                        )));
                                    }
                                    Err(e) => {
                                        let _ = gui_tx_clone.send(GuiEvent::StatusUpdate(format!(
                                            "Không thể gửi lời mời kết bạn tới {user_name}: {e}"
                                        )));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::LookupPhone { phone } => {
                            let session_clone = session.clone();
                            let gui_tx_clone = gui_tx.clone();
                            let ctx_clone = egui_ctx.clone();
                            tokio::spawn(async move {
                                let s = session_clone.lock().await.clone();
                                match crate::chat::find_user_by_phone(&s, &phone).await {
                                    Ok(profile) => {
                                        let _ = gui_tx_clone
                                            .send(GuiEvent::PhoneLookupSuccess(profile));
                                    }
                                    Err(e) => {
                                        crate::logger::log_error(
                                            "gui::lookup_phone",
                                            &e.to_string(),
                                        );
                                        let _ = gui_tx_clone
                                            .send(GuiEvent::PhoneLookupFailed(e.to_string()));
                                    }
                                }
                                ctx_clone.request_repaint();
                            });
                        }
                        WorkerCmd::LoginPassword { phone, pass } => {
                            if let Some(task)=current_qr_task.take(){task.abort();}
                            let mut local=session.lock().await.clone();local.logout();
                            let tx=gui_tx.clone();let ctx=egui_ctx.clone();
                            current_qr_task=Some(tokio::spawn(async move {
                                let pass=zeroize::Zeroizing::new(pass);
                                let result:anyhow::Result<()>=async {
                                    crate::login::login_by_password(&mut local,&phone,&pass,"VN").await?;
                                    let info=crate::login::get_login_info(&local).await?;
                                    if let Some(data)=info.get("data"){crate::login::apply_login_config(&mut local,data);local.apply_server_info(data);}
                                    let _=local.sync_profile_me().await;
                                    crate::account_storage::stage_login(&local)?;
                                    let _=tx.send(GuiEvent::RestartForLogin);ctx.request_repaint();Ok(())
                                }.await;
                                if let Err(error)=result{let _=tx.send(GuiEvent::LoginFailed(login_error_message(&error)));ctx.request_repaint();}
                            }));
                        }

                    }
                }
            });
        })
        .expect("Failed to spawn zalo-worker thread");
}


#[cfg(test)]mod login_message_tests {
    use super::*;
    #[test]fn login_errors_hide_request_urls(){let text=login_error_message(&anyhow::anyhow!("error at https://example.test/?signkey=private"));assert!(!text.contains("http"));assert!(!text.contains("private"));assert!(login_error_message(&anyhow::anyhow!("hết thời gian chờ quét QR")).contains("hết hạn"));}
}
