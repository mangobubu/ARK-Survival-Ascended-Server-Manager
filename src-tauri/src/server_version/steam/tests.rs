use super::*;
use crate::{app_state::tests::test_runtime, ark_config::server_binary_dir};
use std::fs;

#[test]
fn 登录失败或缺少公开构建时不能把旧输出当成最新版本() {
    let data = r#""2430930" { "depots" { "branches" { "public" { "buildid" "27306884" } } } }"#;
    assert!(parse_query_output(&format!("FAILED!\n{data}")).is_err());
    assert!(parse_query_output("Waiting for user info...OK\nNo app info").is_err());
    let output = format!("Waiting for user info...OK\r\n{data}\nUnloading Steam API...OK");
    assert_eq!(parse_query_output(&output).unwrap().get(), 27306884);
}

#[test]
fn 并发刷新共享结果且失败缓存提前过期() {
    let request = Instant::now();
    let mut entry = CachedBuild {
        directory: String::new(),
        result: Ok(NonZeroU32::new(123).unwrap()),
        checked: Instant::now(),
    };
    assert!(entry.valid_for(request, true));
    assert!(entry.matches_install(NonZeroU32::new(123)));
    assert!(!entry.matches_install(NonZeroU32::new(124)));
    assert!(!entry.matches_install(None));
    entry.checked -= RETRY_DELAY + Duration::from_secs(1);
    assert!(!entry.valid_for(request, true));
    assert!(entry.valid_for(request, false));
    entry.result = Err("超时".into());
    assert!(!entry.valid_for(request, false));
    assert!(!entry.matches_install(None));
}

#[tokio::test]
async fn 安装占用主客户端时查询不会抢占或缓存忙碌状态() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let mut settings = runtime.settings().unwrap();
    settings.steam_cmd_path = temp.path().to_string_lossy().into_owned();
    runtime.save_settings(settings).unwrap();
    let task = runtime.begin_update("asa").unwrap();
    assert_eq!(task.request_slot("ASA").await.unwrap(), 0);
    let busy = public_build_id(&runtime, false).await.unwrap_err();
    assert!(busy.contains("正在安装"));
    drop(task);
    let next = public_build_id(&runtime, false).await.unwrap_err();
    assert_ne!(busy, next);
}

#[tokio::test]
async fn 查询失败保留本机构建且区分缺失程序与清单() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let runtime = test_runtime(root);
    let mut settings = runtime.settings().unwrap();
    settings.steam_cmd_path = root.join("missing").to_string_lossy().into_owned();
    runtime.save_settings(settings).unwrap();
    let instance = ServerInstance {
        id: "genesis".into(),
        install_path: root.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let public = NonZeroU32::new(27306884);
    assert_eq!(
        check_instance(&instance, public).state,
        BuildState::NotInstalled
    );
    fs::create_dir_all(server_binary_dir(root)).unwrap();
    fs::write(asa_server_executable(root), b"test").unwrap();
    assert_eq!(
        check_instance(&instance, public).state,
        BuildState::Unverified
    );
    fs::create_dir(root.join("steamapps")).unwrap();
    fs::write(
        server_appmanifest_path(root),
        r#""AppState" { "appid" "2430930" "buildid" "27306884" "StateFlags" "4" }"#,
    )
    .unwrap();
    assert_eq!(check_instance(&instance, public).state, BuildState::Current);
    assert_eq!(
        check_instance(&instance, NonZeroU32::new(1)).state,
        BuildState::UpdateAvailable
    );
    runtime.upsert_instance(instance).unwrap();
    let report = build_report(&runtime, false).await.unwrap();
    let json = serde_json::to_value(report).unwrap();
    assert!(json["publicBuildId"].is_null());
    assert!(json["error"].is_string());
    assert_eq!(json["instances"]["genesis"]["buildId"], 27306884);
    assert_eq!(json["instances"]["genesis"]["state"], "unavailable");
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "需要 ASA_TEST_STEAMCMD_DIR、ASA_TEST_INSTALL_DIR 和网络，只查询公开信息"]
async fn 实际查询飞升专服公开构建和本机清单() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let mut settings = runtime.settings().unwrap();
    settings.steam_cmd_path = std::env::var("ASA_TEST_STEAMCMD_DIR").unwrap();
    runtime.save_settings(settings).unwrap();
    let root = std::env::var("ASA_TEST_INSTALL_DIR").unwrap();
    runtime
        .upsert_instance(ServerInstance {
            id: "asa".into(),
            install_path: root,
            ..Default::default()
        })
        .unwrap();
    let (startup, desktop, web) = tokio::join!(
        public_build_id(&runtime, false),
        build_report(&runtime, false),
        build_report(&runtime, true),
    );
    let public = startup.unwrap();
    let desktop = desktop.unwrap();
    assert_eq!(desktop.public_build_id, Some(public));
    assert_eq!(web.unwrap().public_build_id, Some(public));
    let local = &desktop.instances["asa"];
    println!(
        "Steam public BuildID {public}，本机 {:?}，状态 {:?}",
        local.build_id, local.state
    );
    assert!(local.build_id.is_some());
}
