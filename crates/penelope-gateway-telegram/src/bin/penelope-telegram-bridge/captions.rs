use super::*;
use std::collections::BTreeMap;
use std::time::Instant;
use url::Url;

const MAX: usize = 4 << 20;
fn video(input: &str) -> Option<String> {
    if input.len() > 1024 || !input.bytes().all(|b| b.is_ascii_graphic() && b != b'\\') {
        return None;
    }
    let url = Url::parse(input).ok()?;
    if url.scheme() != "https"
        || url.port().is_some()
        || url.password().is_some()
        || !url.username().is_empty()
    {
        return None;
    }
    let id = match url.host_str()? {
        "youtu.be" => url.path().strip_prefix('/')?.to_owned(),
        "www.youtube.com" | "m.youtube.com" | "youtube.com" => match url.path() {
            "/watch" => {
                let mut values = url.query_pairs().filter(|(k, _)| k == "v");
                let id = values.next()?.1.into_owned();
                if values.next().is_some() {
                    return None;
                }
                id
            }
            path => path
                .strip_prefix("/shorts/")
                .or_else(|| path.strip_prefix("/live/"))?
                .into(),
        },
        _ => return None,
    };
    (id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)))
    .then_some(id)
}
#[derive(serde::Deserialize)]
pub struct Scope {
    chat: i64,
    topic: i64,
    owner: i64,
}
#[derive(Default)]
pub struct Grants {
    pending: BTreeMap<i64, (Instant, String)>,
}
impl Grants {
    pub fn mark(&mut self, scope: Option<&Scope>, update: &mut Value, now: Instant) {
        if let Some(obj) = update.as_object_mut() {
            obj.remove("_local_captions");
        }
        let Some(scope) = scope else { return };
        let Some(id) = update["update_id"].as_i64() else {
            return;
        };
        let m = &update["message"];
        if m["chat"]["id"] != scope.chat
            || m["message_thread_id"] != scope.topic
            || scope.owner <= 0
        {
            return;
        }
        let owner = m["from"]["id"] == scope.owner && m.get("sender_chat").is_none();
        let admin = m["from"]["id"] == 1087968824 && m["sender_chat"]["id"] == scope.chat;
        if !(admin || owner)
            || [
                "forward_origin",
                "forward_from",
                "forward_from_chat",
                "forward_sender_name",
                "forward_date",
                "via_bot",
                "external_reply",
                "quote",
                "is_automatic_forward",
            ]
            .iter()
            .any(|k| m.get(k).is_some())
            || m["entities"].as_array().into_iter().flatten().any(|e| {
                matches!(
                    e["type"].as_str(),
                    Some("blockquote" | "expandable_blockquote" | "code" | "pre")
                )
            })
        {
            return;
        }
        let mut words = m["text"].as_str().unwrap_or_default().split_whitespace();
        let Some(vid) = words.next_back().and_then(video) else {
            return;
        };
        let phrase = words.collect::<Vec<_>>().join(" ").to_lowercase();
        if !phrase.is_empty()
            && !(owner
                && matches!(
                    phrase.as_str(),
                    "transcris"
                        | "récupère le transcript"
                        | "récupère les sous-titres"
                        | "transcription"
                        | "sous-titres"
                ))
        {
            return;
        }
        self.pending.retain(|_, (end, _)| *end > now);
        if self.pending.len() >= 16 {
            return;
        }
        self.pending
            .insert(id, (now + Duration::from_secs(120), vid));
        update["_local_captions"] = json!("read");
    }
    pub fn redeem(&mut self, id: i64, now: Instant) -> Option<String> {
        self.pending
            .remove(&id)
            .filter(|(end, _)| *end > now)
            .map(|(_, vid)| vid)
    }
}

fn transcript(raw: &[u8]) -> Result<String> {
    ensure!(raw.len() <= MAX);
    let data: Value = serde_json::from_slice(raw)?;
    let mut lines = String::new();
    for event in data["events"].as_array().context("events")? {
        let text = event["segs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s["utf8"].as_str())
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if text.is_empty() {
            continue;
        }
        let t = event["tStartMs"].as_u64().context("timestamp")? / 1000;
        ensure!(t <= 24 * 3600);
        if !lines.is_empty() {
            lines.push('\n')
        }
        lines.push_str(&format!("[{:02}:{:02}] {text}", t / 60, t % 60));
        ensure!(lines.len() <= 750000);
    }
    ensure!(!lines.is_empty());
    Ok(lines)
}

// Only public tracks explicitly advertised in the watch page. Never synthesize a signed URL.
fn track(player: &Value, id: &str) -> Option<(Url, String, bool)> {
    let details = &player["videoDetails"];
    if details["videoId"] != id
        || details["isPrivate"] != false
        || details["isLive"] == true
        || player["playabilityStatus"]["status"] != "OK"
        || player["microformat"]["playerMicroformatRenderer"]["isUnlisted"] != false
    {
        return None;
    }
    let tracks =
        player["captions"]["playerCaptionsTracklistRenderer"]["captionTracks"].as_array()?;
    tracks
        .iter()
        .filter_map(|t| {
            let mut url = Url::parse(t["baseUrl"].as_str()?).ok()?;
            let lang = t["languageCode"].as_str()?;
            if url.scheme() != "https"
                || url.host_str() != Some("www.youtube.com")
                || url.port().is_some()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.path() != "/api/timedtext"
                || !url
                    .query_pairs()
                    .filter(|(k, _)| k == "v")
                    .map(|(_, v)| v)
                    .eq([id])
                || !(2..=30).contains(&lang.len())
                || !lang.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                return None;
            }
            if url.query_pairs().any(|(k, v)| k == "fmt" && v != "json3") {
                return None;
            }
            if !url.query_pairs().any(|(k, _)| k == "fmt") {
                url.query_pairs_mut().append_pair("fmt", "json3");
            }
            Some((url, lang.to_owned(), t["kind"] == "asr"))
        })
        .min_by_key(|(_, lang, auto)| {
            (
                match lang.as_str() {
                    "fr" => 0,
                    "en" => 1,
                    _ => 2,
                },
                *auto,
            )
        })
}
pub async fn fetch(client: &reqwest::Client, id: &str) -> Result<Value> {
    let source = format!("https://www.youtube.com/watch?v={id}");
    let html = bounded(client.get(&source).send().await?.error_for_status()?, MAX).await?;
    let page = std::str::from_utf8(&html)?;
    let (_, raw) = page
        .split_once("var ytInitialPlayerResponse = ")
        .context("Piste absente")?;
    let player = serde_json::Deserializer::from_str(raw)
        .into_iter::<Value>()
        .next()
        .context("Lecteur")??;
    let (url, lang, auto) = track(&player, id).context("Piste absente")?;
    let bytes = bounded(client.get(url).send().await?.error_for_status()?, MAX).await?;
    let text = transcript(&bytes)?;
    let kind = if auto { "automatiques" } else { "publiés" };
    Ok(json!({"body":format!("Sous-titres {kind} ({lang})\n{source}\n\n{text}")}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scoped_single_use() {
        let scope = Scope {
            chat: -10,
            topic: 6,
            owner: 42,
        };
        let now = Instant::now();
        let mut grants = Grants::default();
        let link = "https://youtu.be/abc_DEF-129?si=opaque";
        let msg = json!({"chat":{"id":-10},"message_thread_id":6,"from":{"id":42},"text":link});
        let mut cases = vec![
            json!({"message_thread_id":3}),
            json!({"chat":{"id":-11}}),
            json!({"from":{"id":43}}),
            json!({"forward_origin":{}}),
            json!({"entities":[{"type":"blockquote"}]}),
            json!({"via_bot":{}}),
            json!({"quote":{}}),
            json!({"from":{"id":1087968824},"sender_chat":{"id":-13}}),
            json!({"from":{"id":1087968824},"sender_chat":{"id":-10},"text":format!("transcris {link}")}),
        ];
        for text in [
            format!("/youtube@OtherBot {link}"),
            format!("Ne lis pas {link}"),
            format!("{link} {link}"),
            format!("{link} --exec"),
            "https://www.youtube.com@other.invalid/watch?v=abc_DEF-129".into(),
            "https://youtube.com/watch?v=abc_DEF-129&v=abc_DEF-129".into(),
            "file:///tmp/path".into(),
        ] {
            cases.push(json!({"text":text}));
        }
        for changes in cases {
            let mut m = msg.clone();
            for (k, v) in changes.as_object().unwrap() {
                m[k] = v.clone()
            }
            let mut u = json!({"update_id":11,"message":m,"_local_captions":"read"});
            grants.mark(Some(&scope), &mut u, now);
            assert!(u.get("_local_captions").is_none() && grants.pending.is_empty());
        }
        for text in [
            link.to_owned(),
            format!("transcris {link}"),
            "https://www.youtube.com/watch?v=abc_DEF-129&si=abc".into(),
        ] {
            let mut u = json!({"update_id":11,"message":msg});
            u["message"]["text"] = json!(text);
            grants.mark(Some(&scope), &mut u, now);
            assert_eq!(u["_local_captions"], "read");
            assert!(grants.redeem(12, now).is_none());
            assert_eq!(grants.redeem(11, now).as_deref(), Some("abc_DEF-129"));
            assert!(grants.redeem(11, now).is_none());
            grants.mark(Some(&scope), &mut u, now);
            assert!(grants.redeem(11, now + Duration::from_secs(121)).is_none());
        }
    }
    #[test]
    fn only_public_matching_tracks() {
        let id = "abc_DEF-129";
        let mut p = json!({"playabilityStatus":{"status":"OK"},"videoDetails":{"videoId":id,"isPrivate":false},"microformat":{"playerMicroformatRenderer":{"isUnlisted":false}},"captions":{"playerCaptionsTracklistRenderer":{"captionTracks":[{"baseUrl":"https://www.youtube.com/api/timedtext?v=abc_DEF-129","languageCode":"fr","kind":"asr"}]}}});
        assert!(track(&p, id).is_some());
        assert!(track(&p, "abc_DEF-125").is_none());
        for field in [
            "/videoDetails/isPrivate",
            "/videoDetails/isLive",
            "/microformat/playerMicroformatRenderer/isUnlisted",
        ] {
            let mut bad = p.clone();
            bad["videoDetails"]["isLive"] = json!(false);
            *bad.pointer_mut(field).unwrap() = json!(true);
            assert!(track(&bad, id).is_none());
        }
        for url in [
            "http://www.youtube.com/api/timedtext",
            "https://other.invalid/api/timedtext",
            "https://www.youtube.com/watch",
        ] {
            p["captions"]["playerCaptionsTracklistRenderer"]["captionTracks"][0]["baseUrl"] =
                json!(format!("{url}?v={id}"));
            assert!(track(&p, id).is_none());
        }
        assert_eq!(
            transcript(
                br#"{"events":[{"tStartMs":63000,"segs":[{"utf8":"Un "},{"utf8":"test."}]}]}"#
            )
            .unwrap(),
            "[01:03] Un test."
        );
    }
}
