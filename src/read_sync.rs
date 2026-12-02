//! Own-account read cursors from the live polling queue; never peer seen receipts.
use crate::session::Session;
use anyhow::{ensure,Result};
use serde_json::{Value,json};
use std::collections::HashMap;
type Points=HashMap<(String,String,bool),String>;
#[derive(Debug,Clone,PartialEq,Eq,serde::Serialize,serde::Deserialize)]
pub struct Receipt {pub client_id:String,pub sender_id:String,pub kind:String}
impl Receipt{
    pub fn from_wire(v:&Value,kind:&str)->Option<Self>{
        let string=|k:&str|v[k].as_str().map(str::to_owned).or_else(||v[k].as_u64().map(|n|n.to_string()));
        Some(Self{client_id:string("cliMsgId").or_else(||string("clientId"))?,sender_id:string("uidFrom").or_else(||string("fromId"))?,kind:kind.into()})
    }
}
fn pending()->&'static std::sync::Mutex<Points>{
    static P:std::sync::OnceLock<std::sync::Mutex<Points>>=std::sync::OnceLock::new();
    P.get_or_init(Default::default)
}
pub fn compare(a:&str,b:&str)->Option<std::cmp::Ordering>{
    if a.is_empty()||b.is_empty()||!a.bytes().chain(b.bytes()).all(|c|c.is_ascii_digit()){return None;}
    let a=a.trim_start_matches('0');let b=b.trim_start_matches('0');
    Some(a.len().cmp(&b.len()).then_with(||a.cmp(b)))
}
pub fn capture(owner:&str,v:&Value){
    fn walk(owner:&str,v:&Value,depth:usize){
        if depth>8{return;}
        for name in ["clearUnreads","clearUnreadInfo"]{
            for e in v.get(name).and_then(Value::as_array).into_iter().flatten().take(10000){
                if e.get("sct").is_some(){continue;}
                let string=|key:&str|e[key].as_str().map(str::to_owned).or_else(||e[key].as_u64().map(|n|n.to_string()));
                let (Some(id),Some(point))=(string("idTo"),string("lastMsgId"))else{continue;};
                if id.is_empty()||id=="0"||point.len()>40||compare(&point,"0").is_none_or(|o|!o.is_gt()){continue;}
                let group=e["isGroup"].as_bool()==Some(true)||e["isGroup"].as_i64()==Some(1);
                let mut p=pending().lock().unwrap();
                if p.len()>=10000{continue;}
                let key=(owner.into(),id,group);
                if p.get(&key).is_none_or(|old|compare(&point,old).is_some_and(|o|o.is_gt())){p.insert(key,point);}
            }
        }
        for key in ["data","statusMap"]{if let Some(child)=v.get(key){walk(owner,child,depth+1);}}
    }
    walk(owner,v,0);
}
pub fn drain()->Points{std::mem::take(&mut *pending().lock().unwrap())}
pub fn unread(id:&str,ts:i64,local_ts:i64,server:Option<&String>)->bool{
    server.and_then(|p|compare(id,p)).map(|o|o.is_gt()).unwrap_or(ts>local_ts)
}
pub async fn send(s:&Session,id:&str,group:bool,msg:&str,receipt:&Receipt)->Result<()>{
    ensure!(s.login.is_some()&&compare(msg,"0").is_some_and(|o|o.is_gt()),"Mốc đọc không hợp lệ");
    let id=if group{id.trim_start_matches("group_").trim_start_matches('g')}else{id};
    let data=json!([{"gmi":msg,"cmi":receipt.client_id,"si":receipt.sender_id,"di":if group{id}else{"0"},"mt":receipt.kind,"st":0,"at":0,"cmd":0,"ts":0}]);
    let info=if group{json!({"data":data,"grid":id})}else{json!({"data":data,"senderId":id})};
    let params=s.encoded_params(&json!({"msgInfos":info.to_string(),"imei":s.imei}))?;
    let host=if group{&s.domains.group}else{&s.domains.chat};
    let kind=if group{"group"}else{"message"};
    let v=s.post_form(&format!("{}/api/{kind}/seenv2?{}",host.trim_end_matches('/'),s.common_params()),format!("params={params}")).await?;
    let v=s.maybe_decrypt(v,s.session_key_bytes()).await;
    ensure!(v["error_code"].as_i64()==Some(0),"Máy chủ chưa xác nhận đã xem (mã {:?})",v["error_code"].as_i64());
    Ok(())
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn large_ids_compare_without_precision_loss(){
        assert_eq!(compare("100000000000000000001","99999999999999999999"),Some(std::cmp::Ordering::Greater));
        assert_eq!(compare("pending_1","2"),None);
    }
    #[test]fn receipt_keeps_distinct_server_and_client_identity(){
        let r=Receipt::from_wire(&json!({"msgId":"900","cliMsgId":"123","uidFrom":"77"}),"chat.text").unwrap();
        assert_eq!(r.client_id,"123");assert_eq!(r.sender_id,"77");
        assert!(Receipt::from_wire(&json!({"msgId":"900"}),"chat.text").is_none());
    }
    #[test]fn peer_receipt_does_not_clear_own_unreads(){
        let _=drain();
        capture("fixture",&json!({"seen":{"idTo":"1","lastMsgId":"100"}}));assert!(drain().is_empty());
        capture("fixture",&json!({"data":{"clearUnreads":[{"idTo":"1","lastMsgId":"100"},{"idTo":"2","lastMsgId":"0"}]}}));
        assert_eq!(drain().len(),1);
    }
}
