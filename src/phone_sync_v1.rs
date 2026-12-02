//! Android V1 fallback. Keys stay in RAM; plaintext databases live only in a private TempDir.
use crate::{
    chat::{self, Thread},
    phone_sync::Update,
    session::Session,
    socket::WsEvent,
};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    io::{Read, Write},
    time::Duration,
};
use tokio::sync::{broadcast, watch};
const EXPAND: &str = include_str!("../scripts/mobile_sync_v1.py");

async fn request(s: &Session, public: &str, cleanup: bool) -> Result<Value> {
    let body = if cleanup {
        json!({"public_key":public,"imei":s.imei})
    } else {
        json!({"public_key":public,"imei":s.imei,"pc_name":"ctdozlite Linux","from_seq_id":0,"min_seq_id":0,"is_retry":0,"temp_key":""})
    };
    let p = s.encoded_params(&body)?;
    let endpoint = if cleanup {
        "delete_snapshot_mobile_msg"
    } else {
        "pull_mobile_msg"
    };
    let raw = s
        .get(&format!(
            "{}/api/message/{endpoint}?{}&params={p}",
            s.domains.file.trim_end_matches('/'),
            s.common_params()
        ))
        .await?;
    let v = s.maybe_decrypt(raw, s.session_key_bytes()).await;
    ensure!(
        v["error_code"].as_i64() == Some(0),
        "Máy chủ chưa chấp nhận đồng bộ Android V1"
    );
    Ok(v)
}
fn backup(v: &Value) -> Option<(String, String)> {
    for c in crate::phone_sync::controls(v) {
        if !matches!(c["act_type"].as_str(), Some("transfer_msg" | "syncmsgmb")) {
            continue;
        }
        if c["act"] == "syncmsg_info" {
            let d = &c["data"];
            return Some((
                d["url"].as_str()?.into(),
                d["encrypted_key"].as_str()?.into(),
            ));
        }
    }
    None
}
pub async fn run(
    s: Session,
    mut events: broadcast::Receiver<WsEvent>,
    mut cancel: watch::Receiver<bool>,
    notify: &mut (impl FnMut(Update) + Send),
) -> Result<String> {
    notify(Update::Status(
        "Android chưa phản hồi V2; đang chuyển sang đồng bộ V1…".into(),
    ));
    let rsa = tokio::task::spawn_blocking(|| openssl::rsa::Rsa::generate(2048)).await??;
    let public = B64.encode(openssl::pkey::PKey::from_rsa(rsa.clone())?.public_key_to_der()?);
    request(&s, &public, false).await?;
    notify(Update::Status(
        "Mở Zalo Android và xác nhận yêu cầu đồng bộ V1.".into(),
    ));
    let result=async{
        let deadline=tokio::time::Instant::now()+Duration::from_secs(240);
        let (url,key)=loop{
            let ev=tokio::select!{
                _=cancel.changed()=>bail!("Đã dừng đồng bộ Android"),
                _=tokio::time::sleep_until(deadline)=>bail!("Chưa nhận bản sao từ Android; mở điện thoại rồi thử lại"),
                ev=events.recv()=>ev.context("Kết nối đồng bộ Android bị gián đoạn")?,
            };
            if let Some(pair)=backup(&ev.payload){break pair;}
            for c in crate::phone_sync::controls(&ev.payload){
                if !matches!(c["act_type"].as_str(),Some("transfer_msg"|"syncmsgmb")){continue;}
                let d=&c["data"];
                if c["act"]=="user_confirm"{match d["user_action"].as_i64(){
                    Some(0)=>bail!("Bạn đã từ chối đồng bộ trên Android"),
                    Some(2)=>bail!("Điện thoại đang bận khôi phục lịch sử"),
                    Some(1|3)=>notify(Update::Status("Android đã cho phép; đang chuẩn bị bản sao…".into())),_=>{}
                }}
                if c["act"]=="transfer_error"&&d["error_code"].as_i64().is_some_and(|n|n!=0){
                    bail!("Android báo lỗi đồng bộ V1");
                }
            }
        };
        let dir=tempfile::tempdir()?;
        let encrypted=dir.path().join("snapshot.crypt");
        let mut file=std::fs::File::create(&encrypted)?;
        let download=async{
            let mut response=crate::inline_video::media_response(&s.http,&url).await?;
            ensure!(response.content_length().unwrap_or(0)<=256*1024*1024,"Bản sao Android lớn hơn 256 MiB");
            let mut total=0;
            while let Some(chunk)=response.chunk().await?{total+=chunk.len();ensure!(total<=256*1024*1024,"Bản sao Android quá lớn");file.write_all(&chunk)?;}
            file.flush()?;Ok::<_,anyhow::Error>(())
        };
        tokio::select!{result=tokio::time::timeout(Duration::from_secs(180),download)=>result??,_=cancel.changed()=>bail!("Đã dừng đồng bộ Android")}
        drop(file);
        notify(Update::Status("Đang giải mã bản sao Android theo từng khối…".into()));
        let output=dir.path().to_owned();
        let decoded=tokio::task::spawn_blocking(move||->Result<std::path::PathBuf>{
            let mut raw=zeroize::Zeroizing::new(vec![0; rsa.size() as usize]);
            let n=rsa.private_decrypt(&B64.decode(key)?,&mut raw,openssl::rsa::Padding::PKCS1)?;
            ensure!(n>=16,"Khóa bản sao Android không hợp lệ");
            let ascii=zeroize::Zeroizing::new(raw[..16].iter().map(|b|format!("{b:02X}")).collect::<String>());
            let path=output.join("snapshot.zdb");
            let mut input=std::fs::File::open(encrypted)?;let mut out=std::fs::File::create(&path)?;
            let mut block=vec![0u8;65536];
            loop{
                let mut n=0;while n<block.len(){let k=input.read(&mut block[n..])?;if k==0{break;}n+=k;}
                if n==0{break;}let aligned=n-n%16;
                use cipher::{BlockDecryptMut,KeyIvInit};
                let dec=cbc::Decryptor::<aes::Aes256>::new_from_slices(ascii.as_bytes(),&[0;16])?;
                dec.decrypt_padded_mut::<cipher::block_padding::NoPadding>(&mut block[..aligned]).map_err(|_|anyhow::anyhow!("Không giải mã được bản sao"))?;
                out.write_all(&block[..n])?;
            }
            out.flush()?;Ok(path)
        }).await??;
        let mut child=tokio::process::Command::new("python3");
        child.args(["-I","-c",EXPAND]).arg(decoded).arg(dir.path()).kill_on_drop(true);
        let expanded=tokio::select!{
            result=tokio::time::timeout(Duration::from_secs(120),child.output())=>result??,
            _=cancel.changed()=>bail!("Đã dừng đồng bộ Android"),
        };
        ensure!(expanded.status.success()&&expanded.stdout.len()<1024*1024,"Không giải nén được bản sao Android");
        let names:Vec<String>=serde_json::from_slice(&expanded.stdout)?;
        let (count,unmapped_threads,unmapped_messages)=import(&s,dir.path(),&names,&cancel,notify).await?;
        Ok(format!("Đã xử lý {count} tin nhắn Android V1 (tin trùng được hợp nhất); {unmapped_threads} hội thoại và {unmapped_messages} tin chưa ánh xạ được."))
    }.await;
    let _ = request(&s, &public, true).await;
    result
}

async fn import(
    s: &Session,
    dir: &std::path::Path,
    names: &[String],
    cancel: &watch::Receiver<bool>,
    notify: &mut (impl FnMut(Update) + Send),
) -> Result<(usize, usize, usize)> {
    let mut fids = HashSet::new();
    let mut gids = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let stem = name.trim_end_matches(".db");
        if let Some(id) = stem
            .strip_prefix("group_")
            .and_then(|s| s.parse::<i64>().ok())
        {
            gids.push(id);
        } else if let Ok(id) = stem.parse::<i64>() {
            fids.insert(id);
        }
        let c = open_db(&dir.join(format!("{i}.db")))?;
        let mut st = c.prepare("SELECT DISTINCT SenderId FROM ChatContent WHERE SenderId > 0")?;
        for id in st.query_map([], |r| r.get::<_, i64>(0))? {
            fids.insert(id?);
        }
    }
    let fids: Vec<_> = fids.into_iter().collect();
    let mut users = HashMap::new();
    let mut groups = HashMap::new();
    for i in 0..fids.len().div_ceil(200).max(gids.len().div_ceil(200)) {
        ensure!(!*cancel.borrow(), "Đã dừng đồng bộ Android");
        let fs = &fids[(i * 200).min(fids.len())..((i + 1) * 200).min(fids.len())];
        let gs = &gids[(i * 200).min(gids.len())..((i + 1) * 200).min(gids.len())];
        let p = s.encoded_params(&json!({"fids":fs,"gids":gs}))?;
        let v = s
            .post_form(
                &format!("https://zwid.api.zalo.me/api/znoise?{}", s.common_params()),
                format!("params={p}"),
            )
            .await?;
        let v = s.maybe_decrypt(v, s.session_key_bytes()).await;
        ensure!(
            v["error_code"].as_i64() == Some(0),
            "Không ánh xạ được tài khoản trong bản sao Android"
        );
        for (ids, key, map) in [(fs, "fids", &mut users), (gs, "gids", &mut groups)] {
            if let Some(a) = v["data"][key].as_array() {
                for (id, v) in ids.iter().zip(a) {
                    if let Some(s) = v.as_str().filter(|s| !s.is_empty() && *s != "0") {
                        map.insert(*id, s.to_owned());
                    }
                }
            }
        }
    }
    let mut metadata = chat::load_threads_cache();
    for t in &mut metadata {
        t.messages.clear();
    }
    let own = &s.login.as_ref().unwrap().uin;
    let mut count = 0;
    let mut unmapped_threads = 0;
    let mut unmapped_messages = 0;
    let mut store = crate::store::MessageStore::open("zalo_history.db")?;
    for (i, name) in names.iter().enumerate() {
        ensure!(!*cancel.borrow(), "Đã dừng đồng bộ Android");
        let stem = name.trim_end_matches(".db");
        let group = stem.starts_with("group_");
        let fid = stem.trim_start_matches("group_").parse::<i64>().ok();
        let id = fid.and_then(|id| {
            if group {
                groups.get(&id)
            } else {
                users.get(&id)
            }
        });
        let Some(id) = id else {
            unmapped_threads += 1;
            continue;
        };
        let mut t = metadata
            .iter()
            .find(|t| &t.id == id && t.is_group == group)
            .cloned()
            .unwrap_or_else(|| Thread {
                id: id.clone(),
                name: format!("{} {id}", if group { "Nhóm" } else { "Người dùng" }),
                preview: String::new(),
                time: String::new(),
                avatar: None,
                is_group: group,
                messages: Vec::new(),
            });
        let db = open_db(&dir.join(format!("{i}.db")))?;
        let mut st=db.prepare("SELECT SenderId,CliMsgId,GlbMsgId,MsgType,TimeStamp,MsgContent FROM ChatContent ORDER BY TimeStamp ASC")?;
        let mut rows = st.query([])?;
        while let Some(row) = rows.next()? {
            ensure!(!*cancel.borrow(), "Đã dừng đồng bộ Android");
            let sender: i64 = row.get(0)?;
            let Some(sender) = users.get(&sender) else {
                unmapped_messages += 1;
                continue;
            };
            let mid: i64 = row.get(2)?;
            if mid <= 0 {
                continue;
            }
            let ty: i64 = row.get(3)?;
            let kind = match ty {
                0 => "chat.text",
                2 | 3 | 4 | 31 => "chat.photo",
                6 => "chat.voice",
                10 => "chat.sticker",
                19 => "chat.video",
                22 => "chat.file",
                36 => "chat.undo",
                _ => "chat.recommended",
            };
            let content: Option<String> = row.get(5)?;
            let raw = json!({"msgId":mid.to_string(),"cliMsgId":row.get::<_,i64>(1)?.to_string(),"uidFrom":if sender==own{"0"}else{sender.as_str()},"isOutgoing":sender==own,"dName":if sender==own{"Tôi"}else{sender.as_str()},"ts":row.get::<_,i64>(4)?,"msgType":kind,"content":content.unwrap_or_default()});
            if let Some(m) = chat::parse_chat_message(&raw) {
                t.messages.push(m);
                count += 1;
            }
            if t.messages.len() >= 200 {
                commit(&mut store, &mut t, notify)?;
            }
        }
        if !t.messages.is_empty() {
            commit(&mut store, &mut t, notify)?;
        }
        notify(Update::Status(format!(
            "Đang nhập Android V1 • {count} tin đã xử lý"
        )));
    }
    Ok((count, unmapped_threads, unmapped_messages))
}
fn commit(
    store: &mut crate::store::MessageStore,
    t: &mut Thread,
    notify: &mut impl FnMut(Update),
) -> Result<()> {
    chat::normalize_thread_times(std::slice::from_mut(t));
    crate::store::persist_threads(store, std::slice::from_ref(t))?;
    notify(Update::Threads(vec![t.clone()]));
    t.messages.clear();
    Ok(())
}
fn open_db(path: &std::path::Path) -> Result<rusqlite::Connection> {
    let c =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    c.pragma_update(None, "trusted_schema", false)?;
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_android_v1_backup_notifications_start_an_import() {
        let data=json!({"url":"https://files.zaloapp.com/snapshot","encrypted_key":"encrypted"});
        assert!(backup(&json!({"act_type":"transfer_sync2","act":"syncmsg_info","data":data})).is_none());
        assert!(backup(&json!({"act_type":"transfer_msg","act":"user_confirm","data":data})).is_none());
        let payload=json!({"data":{"controls":[{"content":{"act_type":"transfer_msg","act":"syncmsg_info","data":data.to_string()}}]}});
        assert!(backup(&payload).is_some());
    }
}
