use super::*;
use futures::StreamExt;

async fn measure(url: &str, label: &str, messages: &[Value], limit: usize) -> Result<String> {
    let body = json!({"model":"default_model","messages":messages,"temperature":0,"max_tokens":limit,"stream":true,"stream_options":{"include_usage":true}});
    let start = Instant::now();
    let response = client(600)?.post(url).json(&body).send().await?;
    ensure!(response.status().is_success());
    let mut chunks = response.bytes_stream();
    let mut first = None;
    let mut usage = Value::Null;
    let mut reply = String::new();
    let mut buffer = Vec::new();
    let mut bytes = 0;
    let mut done = false;
    'stream: while let Some(chunk) = chunks.next().await {
        let chunk = chunk?;
        bytes += chunk.len();
        ensure!(bytes <= 2 << 20);
        for b in chunk {
            if b != b'\n' {
                buffer.push(b);
                continue;
            }
            if let Some(data) = std::str::from_utf8(&buffer)?.trim().strip_prefix("data: ") {
                if data == "[DONE]" {
                    done = true;
                    break 'stream;
                }
                let record: Value = serde_json::from_str(data)?;
                if !record["usage"].is_null() {
                    usage = record["usage"].clone()
                }
                for item in record["choices"].as_array().into_iter().flatten() {
                    if let Some(text) = item["delta"]["content"].as_str().filter(|s| !s.is_empty())
                    {
                        first.get_or_insert_with(|| start.elapsed().as_secs_f64());
                        reply.push_str(text);
                    }
                }
            }
            buffer.clear();
        }
    }
    ensure!(
        done && first.is_some() && usage["prompt_tokens"].as_u64().is_some_and(|n| n > 0),
        "Flux MLX incomplet"
    );
    println!(
        "{}",
        json!({"etape":label,"entree":usage["prompt_tokens"],"cache":usage["prompt_tokens_details"]["cached_tokens"],"sortie":usage["completion_tokens"],"premier_fragment_s":first,"total_s":start.elapsed().as_secs_f64()})
    );
    Ok(reply)
}
pub async fn run(long: bool) -> Result<()> {
    let url = "http://127.0.0.1:18182/v1/chat/completions";
    let (system, history, review) = if long {
        (995, 1540, 290)
    } else {
        (90, 225, 120)
    };
    let mut chat = vec![
        json!({"role":"system","content":format!("Test local. Réponds brièvement. {}","Un historique de conversation. ".repeat(system))}),
        json!({"role":"user","content":format!("Document à conserver pour la suite. {}Réponds simplement OK.","Les montagnes et les plaines du nord ont un climat doux. ".repeat(history))}),
    ];
    let reply = measure(url, "historique", &chat, 8).await?;
    measure(
        url,
        "revue",
        &[
            json!({"role":"system","content":"Lecture auxiliaire. Réponds OK."}),
            json!({"role":"user","content":"Texte de revue. ".repeat(review)}),
        ],
        6,
    )
    .await?;
    chat.push(json!({"role":"assistant","content":reply}));
    chat.push(json!({"role":"user","content":"Quel climat est décrit dans le document ?"}));
    measure(url, "question", &chat, 32).await?;
    Ok(())
}
#[tokio::test]
async fn split_sse_requires_usage_and_completion() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    for complete in [true, false] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0; 2048];
            assert!(stream.read(&mut buf).await.unwrap() > 0);
            stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n").await.unwrap();
            if complete {
                stream
                    .write_all(b"data: {\"usage\":{\"prompt_tokens\":2}}\n\ndata: [DONE]\n")
                    .await
                    .unwrap();
            }
        });
        let reply = measure(&url, "test", &[], 2).await;
        server.await.unwrap();
        assert_eq!(reply.is_ok(), complete);
    }
}
