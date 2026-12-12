use super::{record_updated_version, startup::prepare_startup_update};
use crate::{
    app_persistence::read_data,
    app_state::tests::{test_instance, test_runtime},
    ark_config::server_binary_dir,
    instance_query_commands::list_instances_for_runtime,
    models::ServerStatus,
    server_version::server_appmanifest_path,
};
use std::{
    fs,
    num::NonZeroU32,
    time::{Duration, UNIX_EPOCH},
};

#[test]
fn 完成日志区分校验和实际更换构建() {
    let old = NonZeroU32::new(27306884);
    let new = NonZeroU32::new(27306885);
    assert!(super::build_summary(old, old).contains("校验完成"));
    assert!(super::build_summary(old, new).contains("27306884 → 27306885"));
    assert!(super::build_summary(None, new).contains("27306885"));
    assert!(super::build_summary(old, None).contains("未能确认"));
}

#[test]
fn 启动按公开构建选择实例且游戏版本只用于显示() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let root = temp.path().join("ASA");
    let bin = server_binary_dir(&root);
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("ArkAscendedServer.exe"), b"test").unwrap();
    let mut instance = test_instance("asa", ServerStatus::Error);
    instance.install_path = root.to_string_lossy().into_owned();
    instance.pid = None;
    instance.server_version = "v101.17".to_owned();
    runtime.upsert_instance(instance.clone()).unwrap();
    let public = NonZeroU32::new(27306884);
    let needs_update = |target| {
        prepare_startup_update(&runtime, "asa", target)
            .unwrap()
            .is_some()
    };

    // 程序存在但安装清单缺失时，仅在查到公开构建后校验。
    assert!(needs_update(public));
    assert!(!needs_update(None));
    let acf = server_appmanifest_path(&root);
    fs::create_dir_all(acf.parent().unwrap()).unwrap();
    let manifest = r#""AppState" { "appid" "2430930" "buildid" "27306884" "StateFlags" "4" }"#;
    fs::write(&acf, manifest.replace("\"4\"", "\"6\"")).unwrap();
    assert!(needs_update(public));
    fs::write(&acf, manifest).unwrap();
    assert!(!needs_update(public));
    let version_file = root.join("version.txt");
    for different in ["101.9", "101.17"] {
        fs::write(&version_file, different).unwrap();
        assert!(!needs_update(public));
        assert!(needs_update(NonZeroU32::new(27306885)));
        assert!(needs_update(NonZeroU32::new(27306883)));
        assert!(!needs_update(None));
        assert_eq!(
            runtime.get_instance("asa").unwrap().server_version,
            format!("v{different}")
        );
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
    assert!(!needs_update(public));
    fs::remove_file(bin.join("ArkAscendedServer.exe")).unwrap();
    assert!(needs_update(public));
    assert!(needs_update(None));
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
    assert!(prepare_startup_update(&runtime, "asa", NonZeroU32::new(27306884)).is_err());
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
