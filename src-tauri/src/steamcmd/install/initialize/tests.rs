use super::*;
use crate::steamcmd_process::steamcmd_command;
use std::{cell::RefCell, env, fs, io::Write, thread, time::Instant};

const FIXTURE_ENV: &str = "ASA_TEST_STEAMCMD_LIVE_LOG";

#[test]
fn steamcmd_output_fixture() {
    if env::var_os(FIXTURE_ENV).is_none() {
        return;
    }
    print!("\nstdout progress\r");
    io::stdout().flush().unwrap();
    eprintln!("stderr message");
    fs::create_dir("logs").unwrap();
    let mut bootstrap = fs::File::create("logs/bootstrap_log.txt").unwrap();
    bootstrap
        .write_all(b"bootstrap progress\r\npartial")
        .unwrap();

    // 只有父进程在运行中收到三路日志，才允许这个子进程退出。
    let deadline = Instant::now() + Duration::from_secs(10);
    while !Path::new("received").exists() {
        assert!(Instant::now() < deadline, "运行时未收到日志");
        thread::sleep(Duration::from_millis(20));
    }
    bootstrap.write_all(b" line").unwrap();
    print!("final output");
    io::stdout().flush().unwrap();
    std::process::exit(0);
}

#[tokio::test]
async fn streams_logs_before_process_exit_and_drains_final_lines() {
    let directory = tempfile::tempdir().unwrap();
    let mut command = steamcmd_command(&env::current_exe().unwrap(), directory.path());
    command
        .args([
            "--exact",
            "steamcmd::install::initialize::tests::steamcmd_output_fixture",
            "--nocapture",
        ])
        .env(FIXTURE_ENV, "1");
    let lines = RefCell::new(Vec::new());
    run_initialization(
        command,
        directory.path(),
        |line| {
            let mut lines = lines.borrow_mut();
            lines.push(line.to_string());
            if ["stdout progress", "stderr message", "bootstrap progress"]
                .iter()
                .all(|expected| lines.iter().any(|line| line == expected))
            {
                fs::write(directory.path().join("received"), b"ok").unwrap();
            }
        },
        None,
    )
    .await
    .unwrap();

    let lines = lines.into_inner();
    for expected in [
        "stdout progress",
        "stderr message",
        "bootstrap progress",
        "partial line",
        "final output",
    ] {
        assert_eq!(lines.iter().filter(|line| *line == expected).count(), 1);
    }
}
