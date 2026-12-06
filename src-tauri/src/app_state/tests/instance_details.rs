use super::*;
use crate::{
    ark_config, instance_config_commands::write_instance_config,
    instance_config_import_paths::path_text, models::InstanceConfigDraft,
};

fn save_details(
    runtime: &AppRuntime,
    id: &str,
    name: &str,
    details: Value,
) -> Result<ServerInstance, String> {
    let mut config = runtime.get_config(id)?;
    config["sessionName"] = json!(name);
    let draft = serde_json::from_value::<InstanceConfigDraft>(json!({
        "config": config, "mods": runtime.get_mods(id)?, "details": details,
    }))
    .unwrap();
    write_instance_config(runtime, id, draft).map(|(instance, _)| instance)
}

#[test]
fn 切换实例资料会写入新目录并保留旧存档() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let original = runtime
        .create_instance(test_payload(&temp.path().join("original")))
        .unwrap();
    let old_ini = ark_config::config_dir(&original).join("GameUserSettings.ini");
    let original_bytes = fs::read(&old_ini).unwrap();
    let world = ark_config::saved_dir(&original).join("TheIsland_WP.ark");
    fs::write(&world, b"world").unwrap();
    runtime
        .update_instance_server_version(&original.id, "99.1".into())
        .unwrap();
    let destination = temp.path().join("new").join("ASA");
    let updated = save_details(
        &runtime,
        &original.id,
        "周末服",
        json!({
            "map": {"name": "Club ARK", "code": "BobsMissions_WP"},
            "installPath": destination, "description": " 活动日 ",
        }),
    )
    .unwrap();
    assert_eq!(updated.id, original.id);
    assert_eq!(updated.server_version, "");
    assert_eq!(updated.version_state, "未安装");
    let new_ini =
        fs::read_to_string(ark_config::config_dir(&updated).join("GameUserSettings.ini")).unwrap();
    assert!(new_ini.contains("SessionName=周末服"));
    assert!(new_ini.contains("ActiveMods=1005639"));
    assert_eq!(fs::read(&old_ini).unwrap(), original_bytes);
    assert_eq!(fs::read(&world).unwrap(), b"world");
    assert!(
        !ark_config::saved_dir(&updated)
            .join("TheIsland_WP.ark")
            .exists()
    );

    let reloaded = AppRuntime::load_directory(temp.path().into()).unwrap();
    let saved = reloaded.get_instance(&original.id).unwrap();
    assert_eq!(
        (
            saved.name.as_str(),
            saved.map.as_str(),
            saved.description.as_str()
        ),
        ("周末服", "Club ARK", "活动日")
    );
    assert_eq!(
        saved.install_path,
        path_text(&destination.canonicalize().unwrap())
    );
    let arguments =
        ark_config::build_launch_arguments(&saved, &reloaded.get_config(&saved.id).unwrap(), &[]);
    assert!(arguments[0].starts_with("BobsMissions_WP?"));
    assert!(arguments.iter().any(|arg| arg == "-mods=1005639"));
    let cleared = save_details(
        &reloaded,
        &saved.id,
        &saved.name,
        json!({"description": ""}),
    )
    .unwrap();
    assert!(cleared.description.is_empty());
    assert_eq!(cleared.map_code, saved.map_code);
    assert_eq!(cleared.install_path, saved.install_path);
}

#[test]
fn 实例资料校验或持久化失败时保留原记录和目标配置() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let original = runtime
        .create_instance(test_payload(&temp.path().join("first")))
        .unwrap();
    let mut other = test_payload(&temp.path().join("second"));
    other.name = "另一台".into();
    let other = runtime.create_instance(other).unwrap();
    let target = temp.path().join("target");
    let rename = |details| save_details(&runtime, &original.id, "新名称", details);
    assert!(save_details(&runtime, &original.id, &other.name, json!({})).is_err());
    assert!(
        rename(json!({"installPath": other.install_path}))
            .unwrap_err()
            .contains("已由")
    );
    assert!(rename(json!({"map": {"name":"错误地图","code":" "}})).is_err());
    assert!(rename(json!({"installPath": ""})).is_err());
    runtime
        .update_instance_status(&original.id, ServerStatus::Running, None)
        .unwrap();
    assert!(
        rename(json!({"installPath": target}))
            .unwrap_err()
            .contains("先停止")
    );
    assert!(!target.exists());
    assert!(
        rename(json!({"map": {"name":"Aberration","code":"Aberration_WP"}}))
            .unwrap_err()
            .contains("先停止")
    );
    runtime
        .update_instance_status(&original.id, ServerStatus::Stopped, None)
        .unwrap();

    let legacy = temp.path().join("旧版服务端");
    let bin = ark_config::server_binary_dir(&legacy);
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("ShooterGameServer.exe"), []).unwrap();
    assert!(
        rename(json!({"installPath": legacy}))
            .unwrap_err()
            .contains("请选择 ASA 安装目录")
    );

    let dir = ark_config::install_config_dir(&target);
    fs::create_dir_all(&dir).unwrap();
    let ini = dir.join("GameUserSettings.ini");
    let original_ini = "[SessionSettings]\r\nSessionName=目标原名\r\n";
    fs::write(&ini, original_ini).unwrap();
    fs::create_dir(temp.path().join("manager-state.json.tmp")).unwrap();
    assert!(rename(json!({"installPath": target, "description": "新备注"})).is_err());
    let unchanged = runtime.get_instance(&original.id).unwrap();
    assert_eq!(unchanged.name, original.name);
    assert_eq!(unchanged.install_path, original.install_path);
    assert_eq!(unchanged.description, original.description);
    assert_eq!(fs::read_to_string(&ini).unwrap(), original_ini);
}
