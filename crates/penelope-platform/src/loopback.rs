//! One request per connection. Never log the request target or body.
use http_body_util::{BodyExt, Full, Limited};
pub use hyper::{Method, Request, Response, StatusCode, body::Bytes, header};
use hyper::{server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use std::{convert::Infallible, io, sync::Arc, time::Duration};
use tokio::{net::TcpListener, sync::Semaphore, time::timeout};

pub type Reply = Response<Vec<u8>>;
pub fn empty(status: StatusCode) -> Reply {
    let mut response = Response::new(vec![]);
    *response.status_mut() = status;
    response
}
pub async fn serve<F, Fut>(
    listener: TcpListener,
    limit: usize,
    slots: usize,
    handler: F,
) -> io::Result<()>
where
    F: Fn(Request<Bytes>) -> Fut + Sync + Send + 'static,
    Fut: Future<Output = Reply> + Send + 'static,
{
    let permits = Arc::new(Semaphore::new(slots));
    let handler = Arc::new(handler);
    loop {
        let (stream, peer) = listener.accept().await?;
        if !peer.ip().is_loopback() {
            continue;
        }
        let Ok(permit) = permits.clone().try_acquire_owned() else {
            continue;
        };
        let handler = handler.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let service = service_fn(move |request: Request<hyper::body::Incoming>| {
                let handler = handler.clone();
                async move {
                    let (parts, body) = request.into_parts();
                    let response = if parts.headers.contains_key(header::TRANSFER_ENCODING)
                        || parts.headers.get_all(header::HOST).iter().count() != 1
                        || parts.headers.get_all(header::ORIGIN).iter().count() > 1
                    {
                        empty(StatusCode::BAD_REQUEST)
                    } else if let Ok(Ok(bytes)) =
                        timeout(Duration::from_secs(20), Limited::new(body, limit).collect()).await
                    {
                        handler(Request::from_parts(parts, bytes.to_bytes())).await
                    } else {
                        empty(StatusCode::PAYLOAD_TOO_LARGE)
                    };
                    Ok::<_, Infallible>(response.map(|data| Full::new(Bytes::from(data))))
                }
            });
            let _ = timeout(
                Duration::from_secs(115),
                http1::Builder::new()
                    .keep_alive(false)
                    .max_buf_size(32768)
                    .serve_connection(TokioIo::new(stream), service),
            )
            .await;
        });
    }
}
