//! Même validation pour la publication et la relecture des anciennes réponses.
use serde_json::{Value, json};

pub fn short(v: &Value, max: usize) -> bool {
    v.as_str()
        .is_some_and(|s| !s.trim().is_empty() && s.len() <= max && !s.chars().any(char::is_control))
}
fn argument(kind: &str, v: &Value) -> bool {
    match kind {
        "metric" => v.is_number() || short(v, 120),
        "text" => short(v, 1200),
        "gauge" => v.as_f64().is_some_and(|x| (0.0..=100.0).contains(&x)),
        "map" | "bars" | "list" => v.as_array().is_some_and(|rows| {
            (1..=40).contains(&rows.len())
                && rows.iter().all(|r| {
                    short(&r["label"], 160)
                        && (r["detail"].is_null() || short(&r["detail"], 400))
                        && match kind {
                            "map" => {
                                r["lat"].as_f64().is_some_and(|x| x.abs() <= 85.0511)
                                    && r["lon"].as_f64().is_some_and(|x| x.abs() <= 180.0)
                            }
                            "bars" => r["value"].is_number(),
                            _ => true,
                        }
                })
        }),
        _ => false,
    }
}
pub fn render(spec: &Value, args: &Value) -> Option<Value> {
    let mut blocks = Vec::new();
    for b in spec["blocks"].as_array()? {
        let data = &args[b["key"].as_str()?];
        if !argument(b["kind"].as_str()?, data) {
            return None;
        }
        blocks.push(json!({"kind":b["kind"],"title":b["title"],"data":data}));
    }
    Some(json!({"name":spec["name"],"blocks":blocks}))
}

// Un unique bloc display explicitement lié à une publication. Ne jamais extraire
// de commandes, de décisions ou de workflows du Markdown.
pub fn embedded<'a>(
    raw: &str,
    find: impl FnOnce(&str) -> Option<&'a Value>,
) -> Option<(String, Value)> {
    if raw.len() > 96_000 {
        return None;
    }
    let (before, rest) = raw.split_once("```")?;
    let (lang, body) = rest.split_once('\n')?;
    let (json, after) = body.split_once("```")?;
    if !lang.trim().eq_ignore_ascii_case("json")
        || after.contains("```")
        || !before.rsplit('\n').next()?.trim().is_empty()
        || !after.split('\n').next()?.trim().is_empty()
        || !json.rsplit('\n').next()?.trim().is_empty()
    {
        return None;
    }
    // Certains modèles ferment l’objet une fois de trop. N’accepter aucun
    // autre suffixe et valider ensuite chaque argument de la publication.
    let packet: Value = serde_json::from_str(json)
        .ok()
        .or_else(|| serde_json::from_str(json.trim_end().strip_suffix('}')?).ok())?;
    if packet["kind"] != "display" {
        return None;
    }
    let key = packet["plugin"].as_str()?;
    let spec = find(key)?;
    let mut view = render(spec, &packet["args"])?;
    view["key"] = json!(key);
    let text = [before, packet["text"].as_str().unwrap_or_default(), after]
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    Some((text, view))
}

#[test]
fn markdown_is_inert_except_for_one_valid_published_display() {
    let spec = json!({"name":"Atlas","blocks":[{"kind":"map","title":"Points","key":"pins"}]});
    let packet = json!({"kind":"display","plugin":"atlas","text":"B","args":{"pins":[{"label":"Point","lat":18.7,"lon":98.9}]}});
    let raw = format!("A\n\n```json\n{packet}\n```\nC");
    let read = |s: &str| embedded(s, |key| (key == "atlas").then_some(&spec));
    let (text, view) = read(&raw).unwrap();
    assert_eq!(text, "A\n\nB\n\nC");
    assert_eq!(view["blocks"][0]["data"][0]["lat"], 18.7);
    let extra = raw.replace("}\n", "}}\n");
    assert_eq!(read(&extra), read(&raw));
    for invalid in [
        extra.replace("}\n", "}}\n"),
        raw.replace("}\n", "} {}\n"),
        raw.repeat(2),
        raw.replace("atlas", "other"),
        raw.replace("18.7", "91"),
        raw.replace("display", "workflow"),
        raw.replace("display", "approval"),
    ] {
        assert!(read(&invalid).is_none());
    }
}
