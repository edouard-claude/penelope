//! Réponses non fiables. Le modèle décrit un dessin ou un brouillon, jamais une action.
use crate::Widget;
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Artifact {
    Workflow {
        name: String,
        steps: Vec<Step>,
    },
    Widget {
        name: String,
        value: i32,
        layers: Vec<Layer>,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    name: String,
    prompt: String,
    next: usize,
    choices: Option<[String; 2]>,
    otherwise: Option<usize>,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Shape {
    Rect,
    Circle,
    Line,
    Text,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    kind: Shape,
    x: i16,
    y: i16,
    #[serde(default)]
    w: i16,
    #[serde(default)]
    h: i16,
    #[serde(default)]
    text: String,
    color: Option<String>,
    bind: Option<String>,
}
pub enum Draft {
    History(String),
    Widget(Widget),
}
pub fn decode(v: &Value, _thread: usize) -> Option<Draft> {
    match serde_json::from_value(v.clone()).ok()? {
        Artifact::Workflow { name, steps } => {
            if name.trim().is_empty() || name.len() > 200 || steps.is_empty() || steps.len() > 40 {
                return None;
            }
            let len = steps.len();
            let mut text = name;
            for step in steps {
                if step.next > len
                    || step.name.len() > 200
                    || step.prompt.len() > 8192
                    || !matches!((&step.choices, step.otherwise), (None, None))
                        && !matches!((&step.choices,step.otherwise),(Some(_),Some(i)) if i<=len)
                {
                    return None;
                }
                text.push_str(&format!("\n{} · {}", step.name, step.prompt));
            }
            Some(Draft::History(text))
        }
        Artifact::Widget {
            name,
            value,
            layers,
        } => {
            if !(0..=100).contains(&value) || name.trim().is_empty() || name.len() > 200 {
                return None;
            }
            let code = format!("scene:v1:{}", serde_json::to_string(&layers).ok()?);
            render(&code[9..], value).ok()?;
            Some(Draft::Widget(Widget { name, value, code }))
        }
    }
}
pub fn render(data: &str, value: i32) -> Result<String, String> {
    let layers: Vec<Layer> = serde_json::from_str(data).map_err(|_| "Dessin invalide")?;
    if layers.is_empty() || layers.len() > 200 {
        return Err("Nombre de formes invalide".into());
    }
    let mut svg = String::new();
    for Layer {
        kind,
        x,
        y,
        w,
        h,
        text,
        color,
        bind,
    } in layers
    {
        let color = color.as_deref().unwrap_or("#b4a2ff");
        if !color
            .strip_prefix('#')
            .is_some_and(|s| s.len() == 6 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            || text.len() > 500
        {
            return Err("Forme invalide".into());
        }
        let scale = |v: i16, key: &str| {
            if bind.as_deref() == Some(key) {
                i32::from(v) * value.clamp(0, 100) / 100
            } else {
                i32::from(v)
            }
        };
        let (w, h) = (scale(w, "width"), scale(h, "height"));
        svg += &match kind {
            Shape::Rect => {
                format!(r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="{color}"/>"#)
            }
            Shape::Circle => format!(r#"<circle cx="{x}" cy="{y}" r="{w}" fill="{color}"/>"#),
            Shape::Line => format!(r#"<path d="M{x} {y}l{w} {h}" stroke="{color}" fill="none"/>"#),
            Shape::Text => {
                let label = text
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
                    .replace("{value}", &value.to_string());
                format!(
                    r#"<text x="{x}" y="{y}" text-anchor="start" fill="{color}">{label}</text>"#
                )
            }
        }
    }
    Ok(svg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn untrusted_shapes_cannot_supply_code() {
        assert!(
            decode(
                &json!({"kind":"widget","name":"A","value":12,"layers":[],"code":"eval"}),
                0
            )
            .is_none()
        );
        let out = render(
            r#"[{"kind":"text","x":0,"y":0,"text":"<script>{value}"}]"#,
            42,
        )
        .unwrap();
        assert!(out.contains("&lt;script&gt;42"));
    }
    #[test]
    fn historical_gate_is_plain_text() {
        let mut data = json!({"kind":"workflow","name":"A","steps":[{"name":"Lire","prompt":"Lire","next":2},{"name":"OK","prompt":"Valider ?","choices":["Oui","Non"],"next":0,"otherwise":1}]});
        assert!(
            matches!(decode(&data, 4), Some(Draft::History(text)) if text.contains("Valider ?"))
        );
        data["steps"][1]["next"] = json!(7);
        assert!(decode(&data, 4).is_none());
    }
}
