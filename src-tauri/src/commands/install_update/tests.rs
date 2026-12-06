use super::{record_updated_version, startup::prepare_startup_update};
use crate::{
    app_persistence::read_data,
    app_state::tests::{test_instance, test_runtime},
    ark_config::server_binary_dir,
    instance_query_commands::list_instances_for_runtime,
    models::ServerStatus,
};
use std::{
    fs,
    time::{Duration, UNIX_EPOCH},
};

#[test]
fn 启动更新按实际版本选择实例并在完成后持久化和刷新列表() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let root = temp.path().join("ASA");
    let bin = server_binary_dir(&root);
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("ArkAscendedServer.exe"), b"test").unwrap();
    let mut instance = test_instance("asa", ServerStatus::Error);
    instance.install_path = root.to_string_lossy().into_owned();
    instance.pid = None;
    instance.server_version = "v98.28".to_owned();
    runtime.upsert_instance(instance.clone()).unwrap();
    let official = Some("v98.28");
    let needs_update = |target| {
        prepare_startup_update(&runtime, "asa", target)
            .unwrap()
            .is_some()
    };

    // 旧状态文件即使保存了目标版本，无法从安装目录识别版本时仍会更新。
    assert!(needs_update(official));
    assert!(needs_update(None));
    let version_file = root.join("version.txt");
    for different in ["98.23", "98.32"] {
        fs::write(&version_file, different).unwrap();
        assert!(needs_update(official));
        assert!(!needs_update(None));
    }

    let log_dir = root.join("ShooterGame/Saved/Logs");
    fs::create_dir_all(&log_dir).unwrap();
    fs::write(log_dir.join("server.log"), "ARK Version: 98.23").unwrap();
    let utf16_version: Vec<_> = "\u{feff}98.28\r\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    fs::write(version_file, utf16_version).unwrap();
    let completed = record_updated_version(&runtime, instance).unwrap();
    assert_eq!(completed.status, ServerStatus::Stopped);
    assert_eq!(completed.server_version, "v98.28");
    assert_eq!(
        read_data(temp.path()).unwrap().instances[0].server_version,
        "v98.28"
    );
    assert_eq!(
        list_instances_for_runtime(&runtime).unwrap()[0].server_version,
        "v98.28"
    );
    assert!(!needs_update(official));
    fs::remove_file(bin.join("ArkAscendedServer.exe")).unwrap();
    assert!(needs_update(official));
}

#[test]
fn 新程序没有版本信息时不把更新前的日志写成本机版本() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let root = temp.path().join("ASA");
    let bin = server_binary_dir(&root);
    let logs = root.join("ShooterGame/Saved/Logs");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(&logs).unwrap();
    let log = logs.join("server.log");
    fs::write(&log, "ARK Version: 98.23").unwrap();
    fs::File::options()
        .write(true)
        .open(log)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000))
        .unwrap();
    fs::write(bin.join("ArkAscendedServer.exe"), b"test").unwrap();
    let mut instance = test_instance("asa", ServerStatus::Updating);
    instance.install_path = root.to_string_lossy().into_owned();
    instance.server_version = "v98.23".into();
    let updated = record_updated_version(&runtime, instance).unwrap();
    assert!(updated.server_version.is_empty());
    assert!(
        list_instances_for_runtime(&runtime).unwrap()[0]
            .server_version
            .is_empty()
    );
}

#[test]
fn 启动检查尊重实例开关以及运行中和并发任务状态() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let mut instance = test_instance("asa", ServerStatus::Running);
    instance.install_path = temp.path().to_string_lossy().into_owned();
    instance.pid = None;
    runtime.upsert_instance(instance.clone()).unwrap();
    assert!(prepare_startup_update(&runtime, "asa", Some("v98.28")).is_err());
    instance.status = ServerStatus::Stopped;
    runtime.upsert_instance(instance).unwrap();
    let guard = runtime.begin_update("asa").unwrap();
    assert!(prepare_startup_update(&runtime, "asa", None).is_err());
    drop(guard);
    runtime
        .save_config_and_mods(
            "asa",
            serde_json::json!({"adminPassword":"test", "autoUpdateServer":false}),
            vec![],
            &Default::default(),
        )
        .unwrap();
    assert!(
        prepare_startup_update(&runtime, "asa", None)
            .unwrap()
            .is_none()
    );
}
