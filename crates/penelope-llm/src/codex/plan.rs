//! Public Responses transport for ChatGPT plans. No CLI identity or API key.
use super::*;

pub const RESOURCE: &str = "https://api.openai.com/v1";
const NAMESPACE: &str = "penelope";

pub fn body(req: &ChatRequest) -> Value {
    let mut raw = to_responses_body(req, &CodexOptions::default());
    let mut input = raw["input"].take();
    for item in input.as_array_mut().into_iter().flatten() {
        if item["type"] == "function_call" {
            item["namespace"] = json!(NAMESPACE);
        }
    }
    let mut body = json!({"model":raw["model"],"instructions":raw["instructions"],
        "stream":true,"store":false,"input":input});
    if !req.tools.is_empty() {
        body["tools"] = json!([{"type":"namespace","name":NAMESPACE,
            "description":"Local tools approved for this conversation","tools":raw["tools"]}]);
        body["tool_choice"] = raw["tool_choice"].take();
    }
    body
}

struct Strict(ResponsesAccumulator, bool);
fn failure() -> Vec<StreamChunk> {
    vec![StreamChunk::Error {
        message: "Flux ChatGPT invalide ou incomplet, aucun rejeu".into(),
        retryable: false,
        error_type: None,
    }]
}
impl EventAccumulator for Strict {
    fn push_payload(&mut self, data: &str) -> Vec<StreamChunk> {
        if self.1 {
            return vec![];
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            return failure();
        };
        match v["type"].as_str() {
            None | Some("response.failed" | "response.incomplete" | "error") => return failure(),
            Some("response.completed")
                if v["response"]["status"]
                    .as_str()
                    .is_some_and(|s| s != "completed") =>
            {
                return failure();
            }
            Some("response.output_item.done") if v["item"]["type"] == "function_call" => {
                let item = &v["item"];
                if item["namespace"] != NAMESPACE
                    || !item["arguments"]
                        .as_str()
                        .and_then(|a| serde_json::from_str::<Value>(a).ok())
                        .is_some_and(|a| a.is_object())
                {
                    return failure();
                }
            }
            _ => {}
        }
        self.1 = v["type"] == "response.completed";
        self.0.push_payload(data)
    }
    fn on_eof(&mut self) -> Vec<StreamChunk> {
        failure()
    }
}

pub async fn stream(response: reqwest::Response, cancel: CancelToken) -> Result<ChunkStream> {
    let message = match response.status().as_u16() {
        200 => {
            return stream_from_response(
                response,
                cancel,
                "chatgpt".into(),
                crate::provider::DEFAULT_STREAM_IDLE,
                None,
                Box::new(Strict(ResponsesAccumulator::plain(), false)),
            )
            .await;
        }
        401 => "ChatGPT demande une nouvelle connexion",
        403 => "ChatGPT refuse cet accès pour le compte ou l’espace de travail",
        429 => "Limite ChatGPT atteinte",
        400 => "Modèle ou capacité refusé par ChatGPT",
        _ => "Départ ChatGPT incertain, aucun rejeu",
    };
    Err(LlmError::new(LlmErrorKind::Other, message).billed())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_completed_finishes() {
        for kind in [
            "response.failed",
            "response.incomplete",
            "error",
            "response.completed",
        ] {
            let mut a = Strict(ResponsesAccumulator::plain(), false);
            a.push_payload(r#"{"type":"response.output_text.delta","delta":"part"}"#);
            assert!(matches!(
                a.on_eof()[0],
                StreamChunk::Error {
                    retryable: false,
                    ..
                }
            ));
            let v = json!({"type":kind,"response":{"incomplete_details":{"reason":"max_output_tokens"}}});
            let out = a.push_payload(&v.to_string());
            assert_eq!(
                matches!(out.last(), Some(StreamChunk::Done { .. })),
                kind == "response.completed"
            );
        }
    }
}
