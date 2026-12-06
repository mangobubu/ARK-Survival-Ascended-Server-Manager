use super::*;
use crate::{
    app_state::tests::{test_instance, test_runtime},
    asa_server_process::TrackedServerProcess,
};
use std::{cell::RefCell, io::Read, process::Stdio};
use tokio::process::Command;

#[test]
fn waiting_server_fixture() {
    if std::env::var_os("ASA_TEST_WAIT_FOR_STARTUP_LOG").is_some() {
        std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
    }
}

#[tokio::test]
async fn only_the_current_startup_log_can_mark_a_live_starting_instance_running() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = test_runtime(dir.path());
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "server_log_reader::tests::waiting_server_fixture",
        ])
        .env("ASA_TEST_WAIT_FOR_STARTUP_LOG", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let input = child.stdin.take().unwrap();
    let mut instance = test_instance("island", ServerStatus::Starting);
    instance.pid = child.id();
    let pid = instance.pid;
    runtime.upsert_instance(instance).unwrap();
    let started_at = SystemTime::now();
    let process = TrackedServerProcess::attach(child, None, started_at).await;
    runtime
        .lock_processes()
        .unwrap()
        .insert("island".into(), process);
    let log_file = tempfile::NamedTempFile::new().unwrap();
    let cursor = RefCell::new(FileCursor::new(&log_file.as_file().metadata().unwrap(), 0));
    runtime
        .save_server_session(
            "island",
            pid,
            ServerStatus::Starting,
            &crate::app_state::ServerSession {
                started_at,
                capture_console: true,
                cursors: Default::default(),
                recent_lines: Default::default(),
            },
        )
        .unwrap();
    let observe = |start, line: &str| {
        LogReader {
            runtime: &runtime,
            id: "island",
            started_at: start,
            source: LogDirectory::Game,
            finished: false,
        }
        .commit(
            log_file.path(),
            &mut cursor.borrow_mut(),
            format!("{line}\n").as_bytes(),
            false,
        )
        .is_ok_and(|batch| batch.status_changed)
    };

    for line in [
        "RCON Server listening",
        "No Players Connected",
        "Server: Island has successfully started!",
        "Server has completed startup and is now advertising for join",
        &format!("LogChat: Survivor: {STARTUP_COMPLETE_MESSAGE}"),
        &format!("RCON command: Broadcast {STARTUP_COMPLETE_MESSAGE}"),
    ] {
        assert!(!observe(started_at, line), "{line}");
    }
    assert!(!observe(
        started_at - Duration::from_secs(1),
        STARTUP_COMPLETE_MESSAGE
    ));
    assert_eq!(
        runtime.get_instance("island").unwrap().status,
        ServerStatus::Starting
    );
    assert!(
        runtime
            .get_instance("island")
            .unwrap()
            .last_started_at
            .is_none()
    );

    let log = format!(
        "[2026.12.05-01.00.00:000][ 42]LogShooterGame: Display: {STARTUP_COMPLETE_MESSAGE} (8.22GB Mem)"
    );
    assert!(observe(started_at, &log));
    let running = runtime.get_instance("island").unwrap();
    assert_eq!(running.status, ServerStatus::Running);
    assert_eq!(running.pid, pid);
    assert!(running.last_error.is_none());
    assert!(running.last_started_at.is_some());
    assert!(!observe(started_at, STARTUP_COMPLETE_MESSAGE));

    runtime
        .update_instance_status("island", ServerStatus::Stopping, None)
        .unwrap();
    assert!(!observe(started_at, STARTUP_COMPLETE_MESSAGE));
    assert_eq!(
        runtime.get_instance("island").unwrap().status,
        ServerStatus::Stopping
    );

    drop(input);
    let mut process = runtime.lock_processes().unwrap().remove("island").unwrap();
    let crate::asa_server_process::ProcessHandle::Spawned(child) = &mut process.handle else {
        unreachable!()
    };
    child.wait().await.unwrap();
    runtime
        .lock_processes()
        .unwrap()
        .insert("island".into(), process);
    runtime
        .update_instance_status("island", ServerStatus::Starting, None)
        .unwrap();
    assert!(!observe(started_at, STARTUP_COMPLETE_MESSAGE));
}
