//! Saisies propres au propriétaire, transportées hors du journal.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
pub const MAX_DOCUMENT: u64 = 150_000;
pub fn document(name: String, data: &[u8]) -> Option<(String, String)> {
    (!data.is_empty() && data.len() <= MAX_DOCUMENT as usize).then(|| (name, STANDARD.encode(data)))
}
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Document,
    Remember,
    ForgetOne,
    ForgetSession,
    Prompt,
}
impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "mien" => Self::Document,
            "retiens" => Self::Remember,
            "oublie" => Self::ForgetOne,
            "forget" => Self::ForgetSession,
            "p" => Self::Prompt,
            _ => return None,
        })
    }
    pub fn forget(self) -> bool {
        matches!(self, Self::ForgetOne | Self::ForgetSession)
    }
    pub fn field(self) -> &'static str {
        match self {
            Self::ForgetOne => "uid",
            Self::ForgetSession => "id",
            _ => "name",
        }
    }
    pub fn listing(self, selection: &str) -> bool {
        self.forget() && selection.is_empty()
    }
    pub fn write(self, selection: &str) -> bool {
        self != Self::Prompt && !self.listing(selection)
    }
    pub fn ready(self, has_file: bool, input: &str) -> bool {
        match self {
            Self::Document => has_file,
            Self::Remember => !input.trim().is_empty(),
            _ => true,
        }
    }
}
pub fn prompt(value: &str, text: &str) -> String {
    format!("[Prompt MCP · {value}]\n{text}")
}
pub fn packet(
    name: &str,
    thread: &str,
    input: &str,
    confirmed: bool,
    selected: &str,
    file: Option<(String, String)>,
) -> Value {
    let mut params = json!({"name":name,"thread":thread,"input":input.trim(),"confirmed":confirmed,"session":selected});
    if name == "mien"
        && let Some((filename, encoded)) = file
    {
        params["filename"] = json!(filename);
        params["data"] = json!(encoded);
    }
    params
}
#[test]
fn owner_document_limits() {
    assert!(document("a".into(), &[]).is_none());
    assert!(document("a".into(), &vec![1; MAX_DOCUMENT as usize + 1]).is_none());
    let file = document("a".into(), b"data");
    assert_eq!(
        packet("mien", "t", "", true, "", file.clone())["data"],
        "ZGF0YQ=="
    );
    assert!(packet("p", "t", "", true, "", file).get("data").is_none());
    assert!(!Kind::ForgetOne.write(""));
    assert!(Kind::ForgetOne.write("uid"));
}
