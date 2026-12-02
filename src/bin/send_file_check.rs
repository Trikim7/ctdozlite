//! Explicit, single-file delivery through the same attachment path as the GUI.
//! Prints only status, never session secrets or signed URLs. Run with the GUI closed.
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};
use zalo_rust::{chat, session::Session};

async fn verify_bytes(url: &str, path: &std::path::Path) -> Result<bool> {
    ensure!(zalo_rust::inline_video::trusted_media_url(url),"Unexpected media host");
    let expected=std::fs::read(path)?;
    let client=reqwest::Client::builder().redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(45)).build()?;
    // Separate client intentionally has no Zalo cookies or authentication headers.
    let mut response=client.get(url).send().await?.error_for_status()?;
    let mut bytes=0usize;
    let mut hash=Sha256::new();
    while let Some(chunk)=response.chunk().await? {
        bytes+=chunk.len();
        ensure!(bytes<=expected.len(),"Remote file exceeded expected size");
        hash.update(&chunk);
    }
    Ok(bytes==expected.len() && hash.finalize()==Sha256::digest(&expected))
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    ensure!(args.len()==4 && matches!(args[1].as_str(),"--inspect"|"--send-file"),
        "Usage: send_file_check --inspect|--send-file EXACT_CONTACT_NAME ABSOLUTE_FILE");
    let path = std::path::PathBuf::from(&args[3]);
    ensure!(path.is_absolute() && path.is_file(),"Expected an absolute regular file");
    zalo_rust::storage::init_data_directory()?;
    let mut session=Session::new(false,false,false)?;
    session.load_from_file("session.json")?;
    let owner=&session.login.as_ref().ok_or_else(||anyhow::anyhow!("Not logged in"))?.uin;
    let aliases=zalo_rust::nicknames::load(owner);
    let mut targets:Vec<_>=chat::load_threads_cache().into_iter().filter(|t|
        !t.is_group && (t.name==args[2] || zalo_rust::nicknames::display_name(&aliases,t)==args[2])
    ).collect();
    ensure!(targets.len()==1,"Expected exactly one contact, found {}",targets.len());
    let mut target=targets.remove(0);
    println!("unique_contact=true name={} file={} bytes={}",args[2],path.file_name().unwrap().to_string_lossy(),path.metadata()?.len());
    if args[1]=="--inspect" { return Ok(()); }
    let mut socket=zalo_rust::socket::spawn(session.clone());
    tokio::time::timeout(std::time::Duration::from_secs(30),async {
        loop {
            let event=socket.recv().await.ok_or_else(||anyhow::anyhow!("Socket closed"))?;
            if event.cmd==1 { return Ok::<(),anyhow::Error>(()); }
        }
    }).await??;
    println!("socket_ready=true");
    let socket_task=tokio::spawn(async move {while socket.recv().await.is_some() {}});
    let mut cursor=zalo_rust::call::CtrlPollState::default();
    let _=zalo_rust::call::poll_voip_controls(&session,&mut cursor).await;
    let poll_session=session.clone();
    let poll_task=tokio::spawn(async move {
        loop {
            let _=zalo_rust::call::poll_voip_controls(&poll_session,&mut cursor).await;
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        }
    });
    let result=chat::send_attachment(&session,&target.id,false,&path,"").await;
    match result {
        Ok((response,message)) => {
            println!("server_accepted=true code={} message_id_present={} remote_url_present={}",response["error_code"],!message.id.is_empty(),message.link_url.is_some());
            // Save the acknowledged message before any further network verification.
            let id=message.id.clone();
            let remote_url=message.link_url.clone();
            target.messages=vec![message];
            let mut store=zalo_rust::store::MessageStore::open("zalo_history.db")?;
            zalo_rust::store::persist_threads(&mut store,&[target.clone()])?;
            let preview=chat::get_last_msgs(&session,&[target.id.clone()]).await?;
            let mut echoed=vec![chat::Thread { messages:vec![],..target }];
            chat::merge_previews(&mut echoed,&preview);
            println!("conversation_echo_confirmed={}",echoed[0].messages.iter().any(|m|m.id==id));
            if let Some(url)=remote_url {
                match verify_bytes(&url,&path).await {
                    Ok(matches)=>println!("remote_file_sha256_matches={matches}"),
                    Err(_)=>println!("remote_file_verification_unavailable=true"),
                }
            }
        }
        Err(error) => { eprintln!("server_accepted=false error={error}"); socket_task.abort(); poll_task.abort(); return Err(error); }
    }
    socket_task.abort();
    poll_task.abort();
    Ok(())
}
