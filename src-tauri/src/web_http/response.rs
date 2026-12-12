use std::{sync::Arc, time::Duration};
use tokio::{io::AsyncWriteExt, net::TcpStream, sync::broadcast, time::timeout};

const WEB_CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'; form-action 'self'";

pub(crate) struct HttpResponse {
    status: u16,
    reason: &'static str,
    headers: Vec<(String, String)>,
    body: HttpBody,
}

enum HttpBody {
    Full(Vec<u8>),
    Stream(broadcast::Receiver<Arc<str>>),
}

impl HttpResponse {
    pub(crate) fn new(status: u16, reason: &'static str, body: Vec<u8>) -> Self {
        Self {
            status,
            reason,
            headers: Vec::new(),
            body: HttpBody::Full(body),
        }
    }

    pub(crate) fn stream(
        status: u16,
        reason: &'static str,
        body: broadcast::Receiver<Arc<str>>,
    ) -> Self {
        Self {
            status,
            reason,
            headers: Vec::new(),
            body: HttpBody::Stream(body),
        }
    }

    pub(crate) fn empty(status: u16, reason: &'static str) -> Self {
        Self::new(status, reason, Vec::new())
    }

    pub(crate) fn header(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.headers.push((name.into(), value.into()));
    }
}

pub(crate) fn json_response(status: u16, body: Vec<u8>) -> HttpResponse {
    let reason = reason_phrase(status);
    let mut response = HttpResponse::new(status, reason, body);
    response.header("Content-Type", "application/json; charset=utf-8");
    response
}

pub(crate) fn text_response(status: u16, message: &str) -> HttpResponse {
    let reason = reason_phrase(status);
    let mut response = HttpResponse::new(status, reason, message.as_bytes().to_vec());
    response.header("Content-Type", "text/plain; charset=utf-8");
    response
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "OK",
    }
}

pub(crate) async fn write_response(
    stream: &mut TcpStream,
    mut response: HttpResponse,
) -> Result<(), String> {
    let body = std::mem::replace(&mut response.body, HttpBody::Full(Vec::new()));
    match &body {
        HttpBody::Full(bytes) => {
            response.header("Content-Length", bytes.len().to_string());
            response.header("Connection", "close");
        }
        HttpBody::Stream(_) => {
            response.header("Transfer-Encoding", "chunked");
            response.header("Connection", "keep-alive");
        }
    }
    response.header("X-Content-Type-Options", "nosniff");
    response.header("X-Frame-Options", "DENY");
    response.header("Referrer-Policy", "no-referrer");
    response.header(
        "Permissions-Policy",
        "camera=(), microphone=(), geolocation=(), payment=()",
    );
    response.header("Content-Security-Policy", WEB_CONTENT_SECURITY_POLICY);

    let mut head = format!("HTTP/1.1 {} {}\r\n", response.status, response.reason);
    for (name, value) in response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");

    stream
        .write_all(head.as_bytes())
        .await
        .map_err(|error| format!("写入 HTTP 响应头失败：{error}"))?;

    match body {
        HttpBody::Full(bytes) => {
            stream
                .write_all(&bytes)
                .await
                .map_err(|error| format!("写入 HTTP 响应体失败：{error}"))?;
        }
        HttpBody::Stream(mut receiver) => {
            write_event_chunk(stream, b": ASA Server Manager sync stream\n\n").await?;
            loop {
                // 空闲时也探测断开的连接。慢客户端溢出后由 EventSource 重连并校准。
                match timeout(Duration::from_secs(15), receiver.recv()).await {
                    Ok(Ok(frame)) => write_event_chunk(stream, frame.as_bytes()).await?,
                    Err(_) => write_event_chunk(stream, b": keep-alive\n\n").await?,
                    Ok(Err(_)) => break,
                }
            }
            let _ = timeout(Duration::from_secs(5), stream.write_all(b"0\r\n\r\n")).await;
        }
    }
    Ok(())
}

async fn write_event_chunk(stream: &mut TcpStream, chunk: &[u8]) -> Result<(), String> {
    timeout(Duration::from_secs(30), async {
        stream
            .write_all(format!("{:X}\r\n", chunk.len()).as_bytes())
            .await?;
        stream.write_all(chunk).await?;
        stream.write_all(b"\r\n").await
    })
    .await
    .map_err(|_| "Web 实时事件发送超时".to_string())?
    .map_err(|error| format!("写入 Web 实时事件失败：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{io::AsyncReadExt, net::TcpListener};

    #[tokio::test]
    async fn 实时流复用帧并在积压超限后释放订阅() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (mut server, _) = listener.accept().await.unwrap();
        let (sender, receiver) = broadcast::channel(2);
        let response = HttpResponse::stream(200, "OK", receiver);
        for _ in 0..3 {
            sender.send(Arc::from("data: {}\n\n")).unwrap();
        }
        timeout(
            Duration::from_secs(3),
            write_response(&mut server, response),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(sender.receiver_count(), 0);
        drop(server);
        let mut response_text = String::new();
        client.read_to_string(&mut response_text).await.unwrap();
        assert!(response_text.contains("Transfer-Encoding: chunked"));
        assert!(response_text.ends_with("0\r\n\r\n"));
    }
}
