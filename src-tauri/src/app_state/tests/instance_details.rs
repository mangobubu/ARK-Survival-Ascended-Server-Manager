use super::*;
use crate::{
    ark_config,
    instance_config_commands::{
        apply_pending_config, editor_config, save_editor_config, write_instance_config,
    },
    instance_config_import_paths::path_text,
    models::InstanceConfigDraft,
};

#[test]
fn 自动保存写入普通配置并在旧进程退出后应用待重启设置() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let instance = runtime
        .create_instance(test_payload(&temp.path().join("asa")))
        .unwrap();
    let id = &instance.id;
    runtime
        .update_instance_status(id, ServerStatus::Running, None)
        .unwrap();
    let mut draft = editor_config(&runtime, id).unwrap().draft;
    draft.config["sessionName"] = json!("自动保存测试");
    draft.details.description = Some("新备注".into());
    save_editor_config(&runtime, id, draft).unwrap();
    let ini = ark_config::config_dir(&instance).join("GameUserSettings.ini");
    assert!(
        fs::read_to_string(&ini)
            .unwrap()
            .contains("SessionName=自动保存测试")
    );
    assert_eq!(runtime.get_instance(id).unwrap().description, "新备注");
    let mut draft = editor_config(&runtime, id).unwrap().draft;
    let old = draft.config["adminPassword"].clone();
    draft.config["adminPassword"] = json!("new-test-password");
    draft.details.map = Some(crate::models::InstanceMapEdit {
        name: "Aberration".into(),
        code: "Aberration_WP".into(),
    });
    draft.mods = vec![
        serde_json::from_value(json!({
            "id":"123","name":"测试","version":"1","size":"","enabled":true,
        }))
        .unwrap(),
    ];
    save_editor_config(&runtime, id, draft).unwrap();
    let runtime = AppRuntime::load_directory(temp.path().to_path_buf()).unwrap();
    let editor = editor_config(&runtime, id).unwrap();
    assert!(editor.pending_restart);
    assert_eq!(editor.draft.mods[0].id, "123");
    let export =
        crate::import_export::export_instances_for_transfer(&runtime, vec![id.clone()]).unwrap();
    assert!(!export.content.contains("new-test-password"));
    let exported: Value = serde_json::from_str(&export.content).unwrap();
    assert_eq!(
        exported["instances"][0]["instance"]["mapCode"],
        "Aberration_WP"
    );
    assert_eq!(exported["instances"][0]["mods"][0]["id"], "123");
    let payload = serde_json::from_value(json!({
        "name": "待重启配置副本",
        "map": {"name":"The Island","code":"TheIsland_WP"},
        "installPath": temp.path().join("copy"),
    }))
    .unwrap();
    let (copy, _) = runtime.duplicate_instance(id, payload).unwrap();
    assert_eq!(
        runtime.get_config(&copy.id).unwrap()["adminPassword"],
        "new-test-password"
    );
    assert_eq!(runtime.get_mods(&copy.id).unwrap()[0].id, "123");
    assert!(runtime.pending_config(&copy.id).unwrap().is_none());
    assert_eq!(runtime.get_config(id).unwrap()["adminPassword"], old);
    assert_eq!(
        runtime.get_instance(id).unwrap().map_code,
        instance.map_code
    );
    assert!(
        !fs::read_to_string(&ini)
            .unwrap()
            .contains("new-test-password")
    );
    runtime
        .set_instance_pid(id, None, ServerStatus::Stopped)
        .unwrap();
    apply_pending_config(&runtime, id).unwrap();
    assert!(!editor_config(&runtime, id).unwrap().pending_restart);
    assert_eq!(runtime.get_instance(id).unwrap().map_code, "Aberration_WP");
    assert_eq!(runtime.get_mods(id).unwrap()[0].id, "123");
    assert!(
        fs::read_to_string(&ini)
            .unwrap()
            .contains("new-test-password")
    );
}

#[test]
fn 仅修改运行中管理员密码也要保留原连接并允许撤销() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let instance = runtime
        .create_instance(test_payload(&temp.path().join("asa")))
        .unwrap();
    let id = &instance.id;
    runtime
        .update_instance_status(id, ServerStatus::Running, None)
        .unwrap();
    let original = editor_config(&runtime, id).unwrap().draft;
    let mut edit = original.clone();
    edit.config["adminPassword"] = json!("deferred-password");
    save_editor_config(&runtime, id, edit).unwrap();
    assert!(editor_config(&runtime, id).unwrap().pending_restart);
    assert_eq!(
        runtime.get_config(id).unwrap()["adminPassword"],
        original.config["adminPassword"]
    );
    save_editor_config(&runtime, id, original).unwrap();
    assert!(!editor_config(&runtime, id).unwrap().pending_restart);
}

#[test]
fn 待重启配置写入失败仍保留且不会误写其他目录() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let instance = runtime
        .create_instance(test_payload(&temp.path().join("source")))
        .unwrap();
    let id = &instance.id;
    runtime
        .update_instance_status(id, ServerStatus::Running, None)
        .unwrap();
    let mut draft = editor_config(&runtime, id).unwrap().draft;
    let target = temp.path().join("next");
    draft.details.install_path = Some(path_text(&target));
    save_editor_config(&runtime, id, draft).unwrap();
    assert!(!target.exists());
    runtime
        .set_instance_pid(id, None, ServerStatus::Stopped)
        .unwrap();
    fs::write(&target, b"blocked").unwrap();
    assert!(apply_pending_config(&runtime, id).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"blocked");
    assert!(editor_config(&runtime, id).unwrap().pending_restart);
    assert_eq!(
        runtime.get_instance(id).unwrap().install_path,
        instance.install_path
    );
    runtime.delete_instance(id).unwrap();
    assert!(runtime.pending_config(id).unwrap().is_none());
}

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
