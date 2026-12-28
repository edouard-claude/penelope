//! Formats de présentation acceptés dans le journal et dans les sauvegardes.
use crate::artifacts;
use serde_json::Value;
pub mod display;
pub mod gallery;
pub const MAX_BLOCKS: usize = 5;
pub const MAX_ITEMS: usize = 40;

#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq)]
pub struct Widget {
    pub name: String,
    pub code: String,
    pub value: i32,
}
impl Widget {
    pub fn draw(&self) -> Result<String, String> {
        let data = self.code.strip_prefix("scene:v1:").ok_or(
            "Ancien script local. Recrée ce widget en décrivant son rendu dans la galerie.",
        )?;
        artifacts::render(data, self.value)
    }
}
#[test]
fn legacy_script_is_inert() {
    let w = Widget {
        name: "ancien".into(),
        code: "loop {}".into(),
        value: 10,
    };
    assert!(w.draw().is_err());
    assert!(w.view().is_none());
}
pub fn text(v: &Value) -> String {
    v.as_str().map(str::to_owned).unwrap_or_else(|| {
        if v.is_number() {
            v.to_string()
        } else {
            String::new()
        }
    })
}
pub fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub fn presentation(view: &Value) -> Option<Widget> {
    if !(1..=MAX_BLOCKS).contains(&rows(&view["blocks"]).len()) || view.to_string().len() > 96000 {
        return None;
    }
    Some(Widget {
        name: text(&view["name"]),
        code: format!("view:v1:{view}"),
        value: 0,
    })
}
impl Widget {
    pub fn view(&self) -> Option<Value> {
        serde_json::from_str(self.code.strip_prefix("view:v1:")?).ok()
    }
    pub fn key(&self) -> String {
        self.view().map(|v| text(&v["key"])).unwrap_or_default()
    }
}
