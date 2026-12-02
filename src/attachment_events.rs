//! Bounded upload completions from the authenticated control socket.
use serde_json::Value;
use tokio::sync::broadcast;
#[derive(Clone, Debug)]
pub struct Completed {
    pub owner: String,
    pub file_id: String,
    pub url: String,
}
static EVENTS: std::sync::LazyLock<broadcast::Sender<Completed>> =
    std::sync::LazyLock::new(|| broadcast::channel(32).0);
pub fn subscribe() -> broadcast::Receiver<Completed> {
    EVENTS.subscribe()
}
fn string(v: &Value) -> Option<String> {
    v.as_str()
        .map(|s|s.trim().to_owned())
        .or_else(|| v.as_u64().map(|n| n.to_string()))
        .or_else(|| v.as_i64().map(|n| n.to_string()))
}
fn completion(content: &Value) -> Option<(String, String)> {
    if !matches!(
        content.get("act_type")?.as_str()?,
        "file_done" | "video_done"
    ) {
        return None;
    }
    let data = content.get("data")?;
    let parsed;
    let data = if let Some(text) = data.as_str() {
        if text.len() > 16_384 {
            return None;
        }
        parsed = serde_json::from_str::<Value>(text).ok()?;
        &parsed
    } else {
        data
    };
    let id = string(content.get("fileId").or_else(|| data.get("fileId"))?)?;
    let url = data.get("url").or_else(|| data.get("fileUrl"))?.as_str()?;
    if id.is_empty()
        || id == "-1"
        || id == "0"
        || url.len() > 8192
        || !crate::inline_video::trusted_media_url(url)
    {
        return None;
    }
    Some((id, url.into()))
}
pub fn observe(owner: &str, payload: &Value) {
    // Socket pushes may be a single control or an array, whereas polling returns
    // an envelope containing controls. Traverse only protocol wrappers, with a
    // depth/work budget so malformed remote data cannot cause unbounded work.
    fn visit(owner: &str, value: &Value, depth: usize, budget: &mut usize) {
        if depth > 8 || *budget == 0 { return; }
        *budget -= 1;
        if let Some(text) = value.as_str() {
            if text.len() <= 32_768 {
                if let Ok(parsed) = serde_json::from_str::<Value>(text) {
                    visit(owner, &parsed, depth + 1, budget);
                }
            }
        } else if let Some(items) = value.as_array() {
            for item in items.iter().take(256) { visit(owner, item, depth + 1, budget); }
        } else if let Some((file_id, url)) = completion(value) {
            let _ = EVENTS.send(Completed { owner: owner.into(), file_id, url });
        } else {
            for key in ["controls", "content", "data"] {
                if let Some(inner) = value.get(key) { visit(owner, inner, depth + 1, budget); }
            }
        }
    }
    visit(owner, payload, 0, &mut 1024);
}
pub async fn wait(
    receiver: &mut broadcast::Receiver<Completed>,
    owner: &str,
    file_id: &str,
    duration: std::time::Duration,
) -> anyhow::Result<String> {
    tokio::time::timeout(duration, async {
        loop {
            match receiver.recv().await {
                Ok(event) if event.owner == owner && event.file_id == file_id => {
                    return Ok(event.url)
                }
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => anyhow::bail!("Kết nối nhận kết quả tải tệp đã đóng"),
            }
        }
    })
    .await
    .map_err(|_| {
        anyhow::anyhow!(
            "Zalo chưa trả đường dẫn tệp sau thời gian chờ; tệp chưa được gửi. Hãy thử lại."
        )
    })?
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[tokio::test]
    async fn completion_is_correlated_and_private() {
        let mut receiver = subscribe();
        observe(
            "other",
            &json!({"data":{"controls":[{"content":{"act_type":"file_done","fileId":42,"data":{"url":"https://files.zalo.me/a"}}}]}}),
        );
        observe(
            "owner",
            &json!({"data":{"controls":[{"content":{"act_type":"file_done","fileId":7,"data":{"url":"https://files.zalo.me/wrong"}}},{"content":{"act_type":"file_done","fileId":42,"data":{"url":"https://files.zalo.me/ok"}}}]}}),
        );
        assert_eq!(
            wait(
                &mut receiver,
                "owner",
                "42",
                std::time::Duration::from_millis(50)
            )
            .await
            .unwrap(),
            "https://files.zalo.me/ok"
        );
    }
    #[test]
    fn untrusted_or_unrelated_controls_do_not_complete() {
        assert!(completion(
            &json!({"act_type":"typing","fileId":1,"data":{"url":"https://files.zalo.me/a"}})
        )
        .is_none());
        assert!(completion(
            &json!({"act_type":"file_done","fileId":1,"data":{"url":"https://evil.test/a"}})
        )
        .is_none());
    }
    #[tokio::test]
    async fn missing_completion_times_out() {
        let mut r = subscribe();
        assert!(wait(
            &mut r,
            "missing-owner",
            "missing-file",
            std::time::Duration::from_millis(5)
        )
        .await
        .is_err());
    }
    #[tokio::test]
    async fn socket_and_polling_envelopes_complete_the_same_upload() {
        let control = json!({"act_type":"file_done","data":json!({"fileId":93,"fileUrl":"https://files.zalo.me/document"}).to_string()});
        for payload in [
            control.clone(),
            json!([{"content":control.clone()}]),
            json!({"data":[{"controls":[{"content":control.to_string()}]}]}),
            json!({"data":{"data":{"controls":[{"content":control}]}}}),
        ] {
            let mut receiver = subscribe();
            observe("envelope-owner", &payload);
            assert_eq!(wait(&mut receiver,"envelope-owner","93",std::time::Duration::from_millis(50)).await.unwrap(),"https://files.zalo.me/document");
        }
    }
    #[tokio::test]
    async fn document_cdn_completion_does_not_time_out() {
        let mut receiver=subscribe();
        observe("pdf-owner",&json!({"data":{"controls":[{"content":{"act_type":"file_done","fileId":-42,"data":{"url":"https://do37.dlfl.vn/fixture/document"}}}]}}));
        assert_eq!(wait(&mut receiver,"pdf-owner","-42",std::time::Duration::from_millis(50)).await.unwrap(),"https://do37.dlfl.vn/fixture/document");
    }
}
