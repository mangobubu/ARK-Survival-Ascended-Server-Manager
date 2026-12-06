use super::{test_instance, test_runtime};
use crate::{
    ark_config::asa_server_executable, asa_server_process::TrackedServerProcess,
    instance_query_commands::list_instances_for_runtime, models::ServerStatus,
    steamcmd_process::CREATE_NO_WINDOW,
};
use std::{fs, process::Stdio, time::SystemTime};
use tokio::{io::AsyncWriteExt, process::Command};

#[test]
fn recovered_direct_game_uses_its_current_working_set() {
    let server = std::env::current_exe().unwrap();
    let bytes = crate::asa_server_process::recovered_working_set_bytes(std::process::id(), &server);
    assert!(bytes.is_some_and(|size| size > 0));
}

#[tokio::test]
async fn instance_memory_follows_the_game_across_manager_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = test_runtime(dir.path());
    let server = asa_server_executable(dir.path());
    let loader = server.with_file_name("AsaApiLoader.exe");
    let shell = std::env::var_os("ComSpec").unwrap();
    fs::create_dir_all(server.parent().unwrap()).unwrap();
    fs::copy(&shell, &server).unwrap();
    fs::copy(&shell, &loader).unwrap();
    let mut child = Command::new(&loader)
        .args(["/D", "/Q"])
        .current_dir(server.parent().unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id();
    let mut input = child.stdin.take().unwrap();
    let mut instance = test_instance("island", ServerStatus::Starting);
    instance.install_path = dir.path().to_string_lossy().into_owned();
    instance.pid = pid;
    runtime.upsert_instance(instance).unwrap();
    let listed = || list_instances_for_runtime(&runtime).unwrap().remove(0);
    assert!(listed().memory_usage_bytes.is_none(), "只有加载器时应留空");

    input
        .write_all(b".\\ArkAscendedServer.exe /D /Q\r\n")
        .await
        .unwrap();
    let tracked = TrackedServerProcess::attach(child, Some(&server), SystemTime::now()).await;
    runtime
        .lock_processes()
        .unwrap()
        .insert("island".into(), tracked);
    let live = listed();
    assert!(live.memory_usage_bytes.is_some_and(|bytes| bytes > 0));
    let json = serde_json::to_value(&live).unwrap();
    assert_eq!(json["memoryUsageBytes"].as_u64(), live.memory_usage_bytes);
    let imported: crate::models::ServerInstance = serde_json::from_value(json).unwrap();
    assert!(imported.memory_usage_bytes.is_none());
    assert!(
        runtime
            .get_instance("island")
            .unwrap()
            .memory_usage_bytes
            .is_none()
    );

    let mut tracked = runtime.lock_processes().unwrap().remove("island").unwrap();
    assert!(
        listed().memory_usage_bytes.is_some_and(|bytes| bytes > 0),
        "可从已保存的加载器 PID 恢复采样"
    );
    runtime
        .set_instance_pid("island", Some(std::process::id()), ServerStatus::Running)
        .unwrap();
    assert!(
        listed().memory_usage_bytes.is_none(),
        "其他进程占用该 PID 时应留空"
    );
    runtime
        .set_instance_pid("island", pid, ServerStatus::Stopped)
        .unwrap();
    assert!(listed().memory_usage_bytes.is_none());

    drop(input);
    let crate::asa_server_process::ProcessHandle::Spawned(child) = &mut tracked.handle else {
        unreachable!()
    };
    child.wait().await.unwrap();
    assert!(
        tracked.working_set_bytes().is_none(),
        "游戏退出后不能返回旧工作集"
    );
}
