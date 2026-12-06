use super::*;
use std::process::Stdio;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};

const ROLE: &str = "ASA_TEST_RCON_ROLE";
const FIXTURE: &str = "rcon_recorder::tests::后台采集测试子进程";

fn fixture(role: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", FIXTURE, "--nocapture"])
        .env(ROLE, role);
    command
}

#[test]
fn 后台采集测试子进程() {
    match std::env::var(ROLE).as_deref() {
        Ok("server") => {
            io::copy(&mut io::stdin(), &mut io::sink()).unwrap();
        }
        Ok("manager") => {
            let request: Recorder = serde_json::from_reader(io::stdin().lock()).unwrap();
            let mut worker = Command::new(worker_image(&request.directory).unwrap());
            worker
                .args(["--exact", FIXTURE, "--nocapture"])
                .env(ROLE, "collector");
            spawn_worker(&mut worker, &request).unwrap();
        }
        Ok("collector") => run().unwrap(),
        _ => {}
    }
}

async fn launch_and_exit(request: &Recorder) {
    let mut child = tokio::process::Command::from(fixture("manager"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(&serde_json::to_vec(request).unwrap())
        .await
        .unwrap();
    drop(stdin);
    assert!(child.wait().await.unwrap().success());
}

async fn receive(stream: &mut TcpStream, kind: i32, expected: &str) -> i32 {
    let size = stream.read_i32_le().await.unwrap();
    let id = stream.read_i32_le().await.unwrap();
    assert_eq!(stream.read_i32_le().await.unwrap(), kind);
    let mut body = vec![0; (size - 8) as usize];
    stream.read_exact(&mut body).await.unwrap();
    assert_eq!(&body[..body.len() - 2], expected.as_bytes());
    id
}

async fn send(stream: &mut TcpStream, id: i32, kind: i32, body: &[u8]) {
    let mut packet = ((body.len() + 10) as i32).to_le_bytes().to_vec();
    packet.extend(id.to_le_bytes());
    packet.extend(kind.to_le_bytes());
    packet.extend(body);
    packet.extend([0, 0]);
    stream.write_all(&packet).await.unwrap();
}

async fn wait_for(dir: &Path, text: &str) {
    timeout(Duration::from_secs(8), async {
        loop {
            if rcon_history::page(dir, None)
                .unwrap()
                .entries
                .iter()
                .any(|e| e.message.contains(text))
            {
                return;
            }
            sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn 管理器退出后采集仍连接并落盘直至原服务端退出() {
    let temp = tempfile::tempdir().unwrap();
    let mut game = tokio::process::Command::from(fixture("server"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let started_at = TrackedServerProcess::creation_time(&game).unwrap();
    let runtime = crate::app_state::tests::test_runtime(temp.path());
    let mut instance = crate::app_state::tests::test_instance("test", ServerStatus::Starting);
    instance.install_path = temp.path().to_string_lossy().into_owned();
    let log_dir = ark_config::saved_dir(&instance).join("Logs");
    fs::create_dir_all(&log_dir).unwrap();
    let path = log_dir.join("ShooterGame.log");
    let ready = "Server has completed startup and is now advertising for join.";
    fs::write(&path, format!("{ready}\n")).unwrap();
    let session = crate::app_state::ServerSession {
        started_at,
        capture_console: true,
        cursors: crate::server_log_reader::LogFileCursors::before_game_start(&instance),
        recent_lines: Default::default(),
        recent_activity: Default::default(),
    };
    let request = Recorder {
        directory: temp.path().to_owned(),
        server: std::env::current_exe().unwrap(),
        pid: game.id().unwrap(),
        started_at,
        port: listener.local_addr().unwrap().port(),
        password: "fixture".into(),
        startup_logs: Some(InstanceLogReader::new(&runtime, &instance, session)),
    };
    launch_and_exit(&request).await;
    let mut log = File::options().append(true).open(path).unwrap();
    writeln!(log, "LogChat: Admin: {ready}").unwrap();
    assert!(
        timeout(Duration::from_millis(650), listener.accept())
            .await
            .is_err()
    );
    writeln!(log, "[2026.12.06-12.00.00:123][ 21]{ready}").unwrap();
    let accept = async || {
        let (mut stream, _) = timeout(Duration::from_secs(12), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let id = receive(&mut stream, 3, "fixture").await;
        send(&mut stream, id, 0, b"").await;
        send(&mut stream, id, 2, b"").await;
        stream
    };
    let mut first = accept().await;
    let id = receive(&mut first, 2, "GetGameLog").await;
    let bytes = "管理器关闭后：玩家死亡".as_bytes();
    // 拆在中文字符内部，且在响应之后插入 ASA 保活包。
    send(&mut first, id, 0, &bytes[..4]).await;
    send(&mut first, id, 0, &bytes[4..]).await;
    send(&mut first, 0, 0, b"Keep Alive").await;
    wait_for(temp.path(), "管理器关闭后：玩家死亡").await;
    assert!(connected(temp.path(), request.started_at).unwrap());
    launch_and_exit(&request).await;
    assert!(
        timeout(Duration::from_millis(400), listener.accept())
            .await
            .is_err()
    );
    let second_query = receive(&mut first, 2, "GetGameLog").await;
    assert_ne!(id, second_query);
    drop(first);
    let mut second = accept().await;
    let id = receive(&mut second, 2, "GetGameLog").await;
    send(&mut second, id, 0, "重连后：玩家冻结恐龙".as_bytes()).await;
    wait_for(temp.path(), "重连后：玩家冻结恐龙").await;
    rcon_history::clear(temp.path()).unwrap();
    assert!(connected(temp.path(), request.started_at).unwrap());
    let id = receive(&mut second, 2, "GetGameLog").await;
    send(&mut second, id, 0, "清空后：管理员命令".as_bytes()).await;
    wait_for(temp.path(), "清空后：管理员命令").await;
    assert_eq!(
        rcon_history::page(temp.path(), None).unwrap().entries.len(),
        1
    );
    assert!(
        !fs::read_to_string(temp.path().join("history.jsonl"))
            .unwrap()
            .contains("fixture")
    );
    drop(game.stdin.take());
    assert!(game.wait().await.unwrap().success());
    wait_for(temp.path(), "RCON 采集结束").await;
    assert!(!connected(temp.path(), request.started_at).unwrap());
    assert_eq!(
        timeout(Duration::from_secs(2), second.read_u8())
            .await
            .unwrap()
            .unwrap_err()
            .kind(),
        io::ErrorKind::UnexpectedEof
    );
}
