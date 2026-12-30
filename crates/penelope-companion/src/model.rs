#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Atelier,
    Chat,
    #[serde(alias = "Library", alias = "Editor", alias = "Live")]
    Missions,
    Memory,
    Rules,
    Widgets,
}
