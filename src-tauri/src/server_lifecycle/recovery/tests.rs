use super::*;
use crate::{
    app_state::tests::{test_instance, test_runtime},
    asa_server_process::configure_asa_server_hidden_process,
    rcon_players::RconPlayer,
    server_log_reader::{InstanceLogReader, open_console_output},
};
use std::{
    fs,
    io::{BufRead, Write},
    process::Stdio,
    time::SystemTime,
};
use tokio::{
    io::AsyncWriteExt,
    process::{Child, Command},
    time::timeout,
};

fn fixture(dir: &Path) -> (ServerInstance, std::path::PathBuf) {
    let mut instance = test_instance("island", ServerStatus::Running);
    instance.install_path = dir.join("岛屿 实例").to_string_lossy().into_owned();
    instance.pid = None;
    let server = ark_config::asa_server_executable(Path::new(&instance.install_path));
    fs::create_dir_all(server.parent().unwrap()).unwrap();
    fs::copy(std::env::current_exe().unwrap(), &server).unwrap();
    (instance, server)
}

fn spawn(exe: &Path, stdout: Stdio, stderr: Stdio) -> Child {
    let mut cmd = Command::new(exe);
    cmd.args(["--exact", FIXTURE, "--nocapture"])
        .env("ASA_UPGRADE_FIXTURE", "1")
        .current_dir(exe.parent().unwrap())
        .stdin(Stdio::piped())
        .stdout(stdout)
        .stderr(stderr)
        .kill_on_drop(true);
    configure_asa_server_hidden_process(&mut cmd);
    cmd.spawn().unwrap()
}

const FIXTURE: &str = "server_lifecycle::recovery::tests::upgrade_fixture";

#[tokio::test]
async fn disappeared_instance_drains_last_bytes_and_one_manager_owns_the_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let (mut instance, _) = fixture(dir.path());
    let runtime = AppRuntime::load_directory(dir.path().to_owned()).unwrap();
    assert!(AppRuntime::load_directory(dir.path().to_owned()).is_err());
    instance.pid = Some(u32::MAX - 1);
    runtime.upsert_instance(instance.clone()).unwrap();
    let (mut out, _err) = open_console_output(&runtime, &instance.id).unwrap();
    let session = ServerSession {
        started_at: SystemTime::now(),
        capture_console: true,
        cursors: Default::default(),
        recent_lines: Default::default(),
        recent_activity: Default::default(),
    };
    runtime
        .save_server_session(&instance.id, instance.pid, ServerStatus::Running, &session)
        .unwrap();
    drop(runtime);
    out.write_all("离线期间最后一行".as_bytes()).unwrap();
    drop(out);
    let runtime = AppRuntime::load_directory(dir.path().to_owned()).unwrap();
    let Recovery::Absent(Some(saved)) = attach_saved_process(&runtime, &instance).unwrap() else {
        panic!("进程应已退出")
    };
    InstanceLogReader::new(&runtime, &instance, saved)
        .drain(&runtime, &instance.id, |_| {})
        .await;
    assert!(
        runtime
            .query_logs(None)
            .unwrap()
            .iter()
            .any(|l| l.message == "离线期间最后一行")
    );
    runtime
        .set_recovery_error(&instance.id, Some("未能读取进程"))
        .unwrap();
    assert_eq!(
        runtime.with_instance_details(instance.clone()).status,
        ServerStatus::Error
    );
    assert!(runtime.begin_lifecycle_operation(&instance.id).is_err());
    assert!(runtime.begin_update(&instance.id).is_err());
}

#[test]
fn upgrade_fixture() {
    if std::env::var_os("ASA_UPGRADE_FIXTURE").is_none() {
        return;
    }
    let exe = std::env::current_exe().unwrap();
    if exe.ends_with("AsaApiLoader.exe") {
        let status = std::process::Command::new(exe.with_file_name("ArkAscendedServer.exe"))
            .args(["--exact", FIXTURE, "--nocapture"])
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(27));
        return;
    }
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        match line.as_str() {
            "emit" => {
                println!("\noffline stdout");
                eprintln!("offline stderr");
            }
            "quit" => break,
            _ => {}
        }
    }
    std::process::exit(27)
}

fn attach(runtime: &AppRuntime, instance: &ServerInstance) -> ServerSession {
    let Recovery::Attached(session) = attach_saved_process(runtime, instance).unwrap() else {
        panic!("原进程应可接管")
    };
    session
}

#[tokio::test]
async fn upgrade_resumes_same_pid_console_split_line_players_and_exit_code() {
    let dir = tempfile::tempdir().unwrap();
    let (mut instance, exe) = fixture(dir.path());
    let runtime = test_runtime(dir.path());
    let (out, err) = open_console_output(&runtime, &instance.id).unwrap();
    let mut child = spawn(&exe, out.into(), err.into());
    instance.pid = child.id();
    instance.status = ServerStatus::Starting;
    let created = TrackedServerProcess::creation_time(&child).unwrap();
    let session = ServerSession {
        started_at: created,
        capture_console: true,
        cursors: Default::default(),
        recent_lines: Default::default(),
        recent_activity: Default::default(),
    };
    runtime.upsert_instance(instance.clone()).unwrap();
    runtime
        .save_server_session(&instance.id, child.id(), ServerStatus::Starting, &session)
        .unwrap();
    let logdir = ark_config::saved_dir(&instance).join("Logs");
    fs::create_dir_all(&logdir).unwrap();
    let log = logdir.join("ShooterGame.log");
    fs::write(&log, "first line\n地图").unwrap();
    let session = attach(&runtime, &instance);
    let mut logs = InstanceLogReader::new(&runtime, &instance, session);
    logs.poll(&runtime, &instance.id, false, |_| {}).await;
    let player = RconPlayer::new("Mango", "test-player");
    runtime
        .reconcile_online_players(&instance.id, vec![player.clone()])
        .unwrap();
    drop((runtime, logs));

    let mut game_file = fs::OpenOptions::new().append(true).open(&log).unwrap();
    writeln!(
        game_file,
        "加载完成\nServer has completed startup and is now advertising for join."
    )
    .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"emit\n")
        .await
        .unwrap();
    let runtime = AppRuntime::load_directory(dir.path().to_owned()).unwrap();
    let session = attach(&runtime, &runtime.get_instance(&instance.id).unwrap());
    assert_eq!(session.started_at, created);
    let mut logs = InstanceLogReader::new(&runtime, &instance, session);
    timeout(Duration::from_secs(8), async {
        loop {
            logs.poll(&runtime, &instance.id, false, |_| {}).await;
            if runtime
                .query_logs(None)
                .unwrap()
                .iter()
                .any(|line| line.message == "offline stderr")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap_or_else(|e| {
        panic!(
            "{e}，已收录日志 {:?}",
            runtime
                .query_logs(None)
                .unwrap()
                .iter()
                .map(|l| &l.message)
                .collect::<Vec<_>>()
        )
    });
    let running = runtime.get_instance(&instance.id).unwrap();
    assert_eq!(running.pid, child.id());
    assert_eq!(running.status, ServerStatus::Running);
    assert!(
        runtime
            .with_instance_details(running.clone())
            .memory_usage_bytes
            .is_some_and(|n| n > 0)
    );
    assert_eq!(
        runtime
            .reconcile_online_players(&instance.id, vec![])
            .unwrap()
            .left,
        [player]
    );
    drop((runtime, logs));

    let runtime = AppRuntime::load_directory(dir.path().to_owned()).unwrap();
    let session = attach(&runtime, &running);
    InstanceLogReader::new(&runtime, &instance, session)
        .poll(&runtime, &instance.id, false, |_| {})
        .await;
    let history = runtime.query_logs(None).unwrap();
    for expected in [
        "first line",
        "地图加载完成",
        "offline stdout",
        "offline stderr",
    ] {
        assert_eq!(
            history
                .iter()
                .filter(|line| line.message == expected)
                .count(),
            1,
            "{expected}"
        );
    }
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"quit\n")
        .await
        .unwrap();
    timeout(Duration::from_secs(8), child.wait())
        .await
        .unwrap()
        .unwrap();
    let mut procs = runtime.lock_processes().unwrap();
    assert_eq!(
        procs
            .get_mut(&instance.id)
            .unwrap()
            .try_wait()
            .unwrap()
            .unwrap()
            .code(),
        Some(27)
    );
}

#[tokio::test]
async fn legacy_loader_recovers_game_and_rejects_reused_pid_or_creation_time() {
    let dir = tempfile::tempdir().unwrap();
    let (mut instance, server) = fixture(dir.path());
    let loader = server.with_file_name("AsaApiLoader.exe");
    fs::copy(&server, &loader).unwrap();
    let mut child = spawn(&loader, Stdio::null(), Stdio::null());
    let runtime = test_runtime(dir.path());
    instance.pid = child.id();
    runtime.upsert_instance(instance.clone()).unwrap();
    let session = attach(&runtime, &instance);
    assert!(!session.capture_console);
    timeout(Duration::from_secs(8), async {
        loop {
            {
                let mut procs = runtime.lock_processes().unwrap();
                let proc = procs.get_mut(&instance.id).unwrap();
                assert!(proc.try_wait().unwrap().is_none());
                if proc.working_set_bytes().is_some() {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    let pid = child.id().unwrap();
    assert!(
        TrackedServerProcess::recover(std::process::id(), &server, None)
            .unwrap()
            .is_none()
    );
    assert!(
        TrackedServerProcess::recover(pid, &server, Some(SystemTime::UNIX_EPOCH))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        TrackedServerProcess::find_pending(&server, None)
            .unwrap()
            .unwrap()
            .handle
            .id(),
        Some(pid)
    );
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"quit\n")
        .await
        .unwrap();
    drop(child.stdin.take());
    timeout(Duration::from_secs(8), child.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        runtime
            .lock_processes()
            .unwrap()
            .get_mut(&instance.id)
            .unwrap()
            .try_wait()
            .unwrap()
            .unwrap()
            .code(),
        Some(27)
    );
}
