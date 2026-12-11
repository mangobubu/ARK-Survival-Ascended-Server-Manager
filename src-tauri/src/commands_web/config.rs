use super::support::{optional_arg, required_arg, to_json};
use crate::{
    app_state::AppRuntime,
    curseforge, instance_config_commands,
    instance_config_import_paths::path_text,
    instance_data_commands,
    instance_runtime_config::resolve_install_directory,
    models::{InstanceConfigDraft, ModItem},
    path_security::path_starts_with_case_insensitive,
    server_lifecycle::apply_instance_config_and_restart_for_runtime,
};
use serde_json::Value;
use std::path::Path;
use tauri::AppHandle;

pub(super) fn read_server_directory_config(
    runtime: &AppRuntime,
    args: &Value,
) -> Result<Value, String> {
    to_json(
        instance_data_commands::read_server_directory_config_for_runtime(
            runtime,
            required_arg(args, "path")?,
        )?,
    )
}

pub(super) fn list_host_directories(runtime: &AppRuntime, args: &Value) -> Result<Value, String> {
    to_json(instance_data_commands::list_host_directories_for_runtime(
        runtime,
        optional_arg(args, "path")?,
    )?)
}

pub(super) fn get_instance_config(runtime: &AppRuntime, args: &Value) -> Result<Value, String> {
    to_json(instance_config_commands::get_instance_config_for_runtime(
        runtime,
        &required_arg::<String>(args, "instanceId")?,
    )?)
}

pub(super) fn get_instance_mods(runtime: &AppRuntime, args: &Value) -> Result<Value, String> {
    to_json(instance_config_commands::get_instance_mods_for_runtime(
        runtime,
        &required_arg::<String>(args, "instanceId")?,
    )?)
}

pub(super) fn web_install_directory(runtime: &AppRuntime, raw: &str) -> Result<String, String> {
    let target = resolve_install_directory(raw)?;
    let root = Path::new(&runtime.settings()?.server_storage_path)
        .canonicalize()
        .map_err(|error| format!("无法解析服务器存储目录：{error}"))?;
    if target == root || !path_starts_with_case_insensitive(&target, &root) {
        return Err("Web 管理端的实例目录必须是服务器存储目录内的子目录".into());
    }
    Ok(path_text(&target))
}

fn config_draft(runtime: &AppRuntime, args: &Value) -> Result<InstanceConfigDraft, String> {
    let mut draft: InstanceConfigDraft = serde_json::from_value(args.clone())
        .map_err(|error| format!("实例配置参数无效：{error}"))?;
    if let Some(raw) = &draft.details.install_path {
        draft.details.install_path = Some(web_install_directory(runtime, raw)?);
    }
    Ok(draft)
}

pub(super) fn save_instance_config(
    app: &AppHandle,
    runtime: &AppRuntime,
    args: &Value,
) -> Result<Value, String> {
    let instance_id: String = required_arg(args, "instanceId")?;
    to_json(runtime.with_instance_details(
        instance_config_commands::save_config_with_operation_for_runtime(
            app,
            runtime,
            &instance_id,
            config_draft(runtime, args)?,
            optional_arg(args, "sourceClientId")?,
        )?,
    ))
}

pub(super) async fn apply_instance_config(
    app: AppHandle,
    runtime: AppRuntime,
    args: &Value,
) -> Result<Value, String> {
    let instance_id: String = required_arg(args, "instanceId")?;
    let draft = config_draft(&runtime, args)?;
    to_json(
        apply_instance_config_and_restart_for_runtime(
            app,
            runtime,
            instance_id,
            draft,
            optional_arg(args, "sourceClientId")?,
        )
        .await?,
    )
}

pub(super) fn update_instance_mods(
    app: &AppHandle,
    runtime: &AppRuntime,
    args: &Value,
) -> Result<Value, String> {
    let instance_id: String = required_arg(args, "instanceId")?;
    let mods: Vec<ModItem> = required_arg(args, "mods")?;
    to_json(
        instance_config_commands::update_instance_mods_with_operation_for_runtime(
            app,
            runtime,
            &instance_id,
            mods,
        )?,
    )
}

pub(super) fn check_mod_updates(args: &Value) -> Result<Value, String> {
    to_json(instance_config_commands::check_mod_updates_for_runtime(
        required_arg(args, "mods")?,
    )?)
}

pub(super) async fn search_curseforge_mods(
    runtime: &AppRuntime,
    args: &Value,
) -> Result<Value, String> {
    to_json(
        curseforge::search_curseforge_mods_for_runtime(
            runtime,
            required_arg(args, "query")?,
            required_arg(args, "index")?,
            required_arg(args, "pageSize")?,
        )
        .await?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::tests::test_runtime;
    use serde_json::json;

    #[test]
    fn 网页变更实例目录只接受存储目录内的子目录() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = test_runtime(temp.path());
        let root = temp.path().join("servers");
        std::fs::create_dir(&root).unwrap();
        let mut settings = runtime.settings().unwrap();
        settings.server_storage_path = path_text(&root);
        runtime.save_settings(settings).unwrap();

        let mut args = json!({"config": {}, "mods": []});
        assert!(
            config_draft(&runtime, &args)
                .unwrap()
                .details
                .install_path
                .is_none()
        );
        let child_name = "尚未创建";
        args["details"] = json!({"installPath": root.join(child_name)});
        let expected = root.canonicalize().unwrap().join(child_name);
        assert_eq!(
            config_draft(&runtime, &args).unwrap().details.install_path,
            Some(path_text(&expected))
        );
        assert!(!expected.exists());
        for invalid in [
            root.clone(),
            root.join("../outside"),
            temp.path().join("servers-other"),
        ] {
            args["details"]["installPath"] = json!(invalid);
            assert!(config_draft(&runtime, &args).is_err());
        }
    }
}
