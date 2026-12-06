use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::{Duration, timeout},
};

const SERVERDATA_AUTH: i32 = 3;
const SERVERDATA_AUTH_RESPONSE: i32 = 2;
const SERVERDATA_EXECCOMMAND: i32 = 2;
const SERVERDATA_RESPONSE_VALUE: i32 = 0;
const IO_TIMEOUT: Duration = Duration::from_secs(6);
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

pub(crate) struct Connection {
    stream: TcpStream,
    next_id: i32,
}

pub async fn execute(
    host: &str,
    port: u16,
    password: &str,
    command: &str,
) -> Result<String, String> {
    Connection::connect(host, port, password)
        .await?
        .command(command)
        .await
}

impl Connection {
    pub(crate) async fn connect(host: &str, port: u16, password: &str) -> Result<Self, String> {
        if password.trim().is_empty() {
            return Err("RCON 密码不能为空".into());
        }
        let address = format!("{host}:{port}");
        timeout(IO_TIMEOUT, async {
            let mut stream = TcpStream::connect(&address)
                .await
                .map_err(|e| format!("无法连接 RCON {address}：{e}"))?;
            send_packet(&mut stream, 1, SERVERDATA_AUTH, password).await?;
            loop {
                let auth = read_packet(&mut stream).await?;
                if auth.request_id == -1 {
                    return Err("RCON 认证失败，请检查管理员密码".into());
                }
                if auth.request_id == 1 && auth.packet_type == SERVERDATA_AUTH_RESPONSE {
                    return Ok(Self { stream, next_id: 2 });
                }
            }
        })
        .await
        .map_err(|_| format!("连接或认证 RCON 超时：{address}"))?
    }

    pub(crate) async fn command(&mut self, command: &str) -> Result<String, String> {
        let id = self.next_id;
        self.next_id = id.checked_add(1).unwrap_or(2);
        timeout(IO_TIMEOUT, async {
            send_packet(&mut self.stream, id, SERVERDATA_EXECCOMMAND, command).await?;
            let mut body = Vec::new();
            let mut received = false;
            loop {
                // ASA 没有可靠的多包结束标志。先窥探后续包，再完整读取，避免在半个包上取消读取。
                if received {
                    match timeout(Duration::from_millis(100), self.stream.peek(&mut [0])).await {
                        Ok(Ok(n)) if n > 0 => {}
                        Ok(Err(e)) => return Err(format!("读取 RCON 响应失败：{e}")),
                        _ => break,
                    }
                }
                let packet = read_packet(&mut self.stream).await?;
                if packet.request_id != id {
                    continue;
                }
                if !matches!(
                    packet.packet_type,
                    SERVERDATA_RESPONSE_VALUE | SERVERDATA_EXECCOMMAND
                ) {
                    return Err("RCON 返回了未知响应类型".into());
                }
                if body.len() + packet.body.len() > MAX_RESPONSE_BYTES {
                    return Err("RCON 响应超出大小限制".into());
                }
                body.extend(packet.body);
                received = true;
            }
            Ok(String::from_utf8_lossy(&body).into_owned())
        })
        .await
        .map_err(|_| "等待 RCON 命令响应超时".to_string())?
    }
}

struct RconPacket {
    request_id: i32,
    packet_type: i32,
    body: Vec<u8>,
}

async fn send_packet(
    stream: &mut TcpStream,
    request_id: i32,
    packet_type: i32,
    body: &str,
) -> Result<(), String> {
    let body_bytes = body.as_bytes();
    let packet_size = 4 + 4 + body_bytes.len() + 2;
    let mut buffer = Vec::with_capacity(packet_size + 4);
    buffer.extend_from_slice(&(packet_size as i32).to_le_bytes());
    buffer.extend_from_slice(&request_id.to_le_bytes());
    buffer.extend_from_slice(&packet_type.to_le_bytes());
    buffer.extend_from_slice(body_bytes);
    buffer.extend_from_slice(&[0, 0]);

    timeout(Duration::from_secs(6), stream.write_all(&buffer))
        .await
        .map_err(|_| "发送 RCON 命令超时".to_string())?
        .map_err(|error| format!("发送 RCON 命令失败：{error}"))
}

async fn read_packet(stream: &mut TcpStream) -> Result<RconPacket, String> {
    let mut size_bytes = [0_u8; 4];
    timeout(Duration::from_secs(6), stream.read_exact(&mut size_bytes))
        .await
        .map_err(|_| "读取 RCON 响应超时".to_string())?
        .map_err(|error| format!("读取 RCON 响应失败：{error}"))?;

    let size = i32::from_le_bytes(size_bytes);
    if !(10..=MAX_RESPONSE_BYTES as i32 + 10).contains(&size) {
        return Err(format!("RCON 响应长度异常：{size}"));
    }

    let mut payload = vec![0_u8; size as usize];
    timeout(Duration::from_secs(6), stream.read_exact(&mut payload))
        .await
        .map_err(|_| "读取 RCON 响应内容超时".to_string())?
        .map_err(|error| format!("读取 RCON 响应内容失败：{error}"))?;

    if !payload.ends_with(&[0, 0]) {
        return Err("RCON 响应缺少结束符".into());
    }
    Ok(RconPacket {
        request_id: i32::from_le_bytes(payload[..4].try_into().unwrap()),
        packet_type: i32::from_le_bytes(payload[4..8].try_into().unwrap()),
        body: payload[8..payload.len() - 2].to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn 空密码拒绝执行() {
        let error = execute("127.0.0.1", 1, "", "saveworld")
            .await
            .expect_err("应拒绝空密码");
        assert!(error.contains("不能为空"));
    }
}
