//! Borne prudente en octets UTF-8 du JSON final, images incluses. Aucun contenu dans le manifeste.
use crate::{ChatRequest, LlmError, LlmErrorKind, Result};
use penelope_kernel::config::Resources;
use serde_json::Value;
use sha2::{Digest, Sha256};
#[derive(Debug, serde::Serialize)]
pub struct Block {
    pub source: String,
    pub bytes: u64,
    pub version: String,
}
#[derive(Debug, serde::Serialize)]
pub struct Manifest {
    pub blocks: Vec<Block>,
    pub estimated_input: u64,
    pub input_source: &'static str,
    pub output: u64,
    pub margin: u64,
    pub window: u64,
}
impl Manifest {
    pub fn total(&self) -> u64 {
        self.estimated_input
            .saturating_add(self.output)
            .saturating_add(self.margin)
    }
}
pub fn measure(body: &Value, window: u64, margin: u64) -> Manifest {
    let mut blocks = Vec::new();
    for kind in ["messages", "tools"] {
        for (i, item) in body[kind].as_array().into_iter().flatten().enumerate() {
            let bytes = serde_json::to_vec(item).expect("JSON");
            let role = item["role"].as_str().unwrap_or("schema");
            blocks.push(Block {
                source: format!("{kind}/{i}/{role}"),
                bytes: bytes.len() as u64,
                version: format!("{:x}", Sha256::digest(&bytes)),
            });
        }
    }
    Manifest {
        blocks,
        input_source: "json_bytes",
        estimated_input: serde_json::to_vec(body).expect("JSON").len() as u64,
        output: body["max_tokens"].as_u64().unwrap_or(0),
        margin,
        window,
    }
}
pub fn prepare(req: &mut ChatRequest, window: u64, r: &Resources) -> Result<(Value, Manifest)> {
    let (body, manifest) = render(req, window, r);
    check(&manifest)?;
    Ok((body, manifest))
}
pub(crate) fn render(req: &mut ChatRequest, window: u64, r: &Resources) -> (Value, Manifest) {
    req.tools.sort_by(|a, b| a.name.cmp(&b.name));
    req.max_tokens.get_or_insert(r.output_tokens);
    let body = crate::provider::to_openai_body(req);
    let manifest = measure(&body, window, r.margin_tokens);
    (body, manifest)
}
pub(crate) fn check(manifest: &Manifest) -> Result<()> {
    let window = manifest.window;
    if manifest.total() > window {
        return Err(LlmError::new(
            LlmErrorKind::ContextLength,
            format!(
                "ContextTooLarge : estimation {} avec sortie et marge, fenêtre {window} ({})",
                manifest.total(),
                manifest.input_source
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CancelToken, Catalog, ChatMessage, OpenAiCompatProvider, Provider, StreamChunk};
    #[test]
    fn local_counts_distinguish_byte_overestimate_and_real_overflow() {
        let mut m = measure(
            &serde_json::json!({"messages":[{"role":"user","content":"a".repeat(85897)}],"max_tokens":768}),
            26119,
            1024,
        );
        assert!(check(&m).is_err());
        m.estimated_input = 24327;
        m.input_source = "mlx_template";
        assert!(check(&m).is_ok());
        m.window -= 1;
        assert!(check(&m).is_err());
    }
    #[tokio::test]
    #[ignore = "MLX déjà lancé, modèle et fenêtre explicitement choisis"]
    async fn v2_mlx_bench() {
        let model = std::env::var("PENELOPE_BENCH_MLX").unwrap();
        let window = std::env::var("PENELOPE_BENCH_WINDOW")
            .unwrap()
            .parse()
            .unwrap();
        let url = std::env::var("PENELOPE_BENCH_URL").unwrap();
        assert!(penelope_kernel::config::loopback_url(&url) && model.starts_with("local:"));
        let cat = Catalog::new();
        cat.admission
            .configure(Resources::default(), Some(std::env::temp_dir()));
        let provider = OpenAiCompatProvider::new(url, "", cat.clone())
            .unwrap()
            .with_window(window);
        for k in [8, 32, 64, 160, 256] {
            let req = ChatRequest {
                model: model.clone(),
                messages: vec![ChatMessage::user(format!(
                    "{}\nRéponds uniquement OK.",
                    "abc ".repeat(k * 1024)
                ))],
                max_tokens: Some(64),
                stream: true,
                ..Default::default()
            };
            for pass in 1..=2 {
                let start = std::time::Instant::now();
                let mut first = None;
                let Ok(mut stream) = provider
                    .chat_stream(req.clone(), CancelToken::default())
                    .await
                else {
                    println!("MLX k={k} refus ou attente");
                    break;
                };
                let mut usage = None;
                while let Some(c) = stream.recv().await {
                    match c {
                        StreamChunk::Delta { .. } => {
                            first.get_or_insert(start.elapsed());
                        }
                        StreamChunk::Usage(u) => usage = Some(u),
                        StreamChunk::Error { .. } => panic!("flux interrompu"),
                        _ => {}
                    }
                }
                println!(
                    "MLX k={k} passe={pass} premier={first:?} durée={:?} usage={usage:?} kv=inconnu charge={}",
                    start.elapsed(),
                    cat.admission.status()
                );
            }
        }
    }
}
