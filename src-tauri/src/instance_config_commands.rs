use crate::{
    app_state::{AppRuntime, normalize_required_rcon_config},
    ark_config,
    command_events::InstanceLogEmitter,
    models::{InstanceConfigDraft, InstanceDetailsEdits, ModItem, ServerInstance, ServerStatus},
    sync_events::{INSTANCE_CONFIG_CHANGED_EVENT, INSTANCES_CHANGED_EVENT},
    window_controls, windows_firewall,
};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, State};

pub(crate) mod batch;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EditorConfig {
    #[serde(flatten)]
    pub(crate) draft: InstanceConfigDraft,
    pub(crate) pending_restart: bool,
}

#[derive(Serialize)]
pub(crate) struct SavedInstance {
    // 保留原有顶层实例字段，旧版 Web 客户端仍可读取。
    #[serde(flatten)]
    instance: ServerInstance,
    editor: Option<EditorConfig>,
}

pub(crate) fn editor_config(runtime: &AppRuntime, id: &str) -> Result<EditorConfig, String> {
    if let Some(draft) = runtime.pending_config(id)? {
        return Ok(EditorConfig {
            draft,
            pending_restart: true,
        });
    }
    Ok(EditorConfig {
        draft: InstanceConfigDraft::new(
            get_instance_config_for_runtime(runtime, id)?,
            runtime.get_mods(id)?,
            None,
        ),
        pending_restart: false,
    })
}

#[tauri::command]
pub(crate) fn get_instance_editor(
    runtime: State<'_, AppRuntime>,
    instance_id: String,
) -> Result<EditorConfig, String> {
    editor_config(runtime.inner(), &instance_id)
}

pub(crate) fn get_instance_config_for_runtime(
    runtime: &AppRuntime,
    instance_id: &str,
) -> Result<Value, String> {
    let instance = runtime.get_instance(instance_id)?;
    crate::ark_config_ini::overrides::editable_config(
        &ark_config::config_dir(&instance),
        runtime.get_config(instance_id)?,
    )
}

pub(crate) fn get_instance_mods_for_runtime(
    runtime: &AppRuntime,
    instance_id: &str,
) -> Result<Vec<ModItem>, String> {
    // 编辑器与批量列表都以已保存的待重启草稿为准。运行中的进程仍读取原列表。
    let data = runtime.read_state()?;
    if let Some(draft) = data.pending_configs.get(instance_id) {
        return Ok(draft.mods.clone());
    }
    Ok(data
        .mods
        .get(instance_id)
        .map_or_else(Vec::new, |mods| mods.as_ref().clone()))
}

pub(crate) fn write_instance_config(
    runtime: &AppRuntime,
    instance_id: &str,
    draft: InstanceConfigDraft,
) -> Result<(ServerInstance, ark_config::AppliedConfig), String> {
    let InstanceConfigDraft {
        config,
        mods,
        details,
    } = draft;
    validate_mods(&mods)?;
    let config = normalize_required_rcon_config(config)?;
    let instance = runtime.validate_config_metadata(instance_id, &config, &details)?;
    let current = runtime.get_instance(instance_id)?;
    let new_directory = instance.install_path != current.install_path;
    if (new_directory || instance.map_code != current.map_code)
        && (!matches!(current.status, ServerStatus::Stopped | ServerStatus::Error)
            || runtime.lock_processes()?.contains_key(instance_id)
            || current
                .pid
                .map(crate::steamcmd_process::process_is_running)
                .transpose()?
                .unwrap_or(false))
    {
        return Err("切换地图或实例目录请先停止实例，或点击「重启」".into());
    }
    // 旧目录的配置不是新目录现有 INI 的比较基准。
    let previous = if new_directory {
        None
    } else {
        Some(runtime.get_config(instance_id)?)
    };
    let applied = ark_config::apply_with_previous(&instance, &config, &mods, previous.as_ref())?;
    let instance =
        match runtime.save_config_and_mods(instance_id, applied.config.clone(), mods, &details) {
            Ok(instance) => instance,
            Err(error) => return Err(applied.backups.restore(error)),
        };
    Ok((instance, applied))
}

pub(crate) fn save_config_for_runtime(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance_id: &str,
    draft: InstanceConfigDraft,
    source_client_id: Option<&str>,
    emit_log: InstanceLogEmitter,
) -> Result<ServerInstance, String> {
    let (instance, applied) = write_instance_config(runtime, instance_id, draft)?;
    let firewall_rules = windows_firewall::ensure_instance_firewall_rules(&instance)?;
    emit_log(
        app,
        runtime,
        &instance.name,
        "success",
        &format!(
            "配置已保存：{}、{}、{}，配置目录：{}，启动参数 {} 项",
            applied.game_user_settings_path.to_string_lossy(),
            applied.game_ini_path.to_string_lossy(),
            applied.engine_ini_path.to_string_lossy(),
            applied.config_dir.to_string_lossy(),
            applied.launch_arguments.len()
        ),
    )?;
    if !firewall_rules.is_empty() {
        let _ = emit_log(
            app,
            runtime,
            &instance.name,
            "success",
            &format!(
                "Windows 防火墙规则已确认：{}",
                windows_firewall::format_rule_summaries(&firewall_rules)
            ),
        );
    }
    publish_instance_config_changed(app, runtime, instance_id, source_client_id)?;
    publish_instances_changed(app);
    Ok(instance)
}

pub(crate) fn save_config_with_operation_for_runtime(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance_id: &str,
    draft: InstanceConfigDraft,
    source_client_id: Option<String>,
) -> Result<SavedInstance, String> {
    let _configuration_operation = runtime.begin_configuration_operation()?;
    let _operation = runtime.begin_lifecycle_operation(instance_id)?;
    let instance = runtime.with_instance_details(save_editor_config(runtime, instance_id, draft)?);
    // 已原子写入的配置不因其他窗口接收事件失败而被标记成未保存。
    let editor = editor_config(runtime, instance_id).ok();
    if let Some(editor) = &editor {
        let _ = publish_editor_snapshot(app, &instance, editor, source_client_id.as_deref());
    }
    Ok(SavedInstance { instance, editor })
}

fn editable_instance(runtime: &AppRuntime, id: &str) -> Result<ServerInstance, String> {
    let current = runtime.get_instance(id)?;
    if !matches!(
        current.status,
        ServerStatus::Running | ServerStatus::Stopped | ServerStatus::Error
    ) {
        return Err("实例正在执行其他任务，请等待任务结束后再试".into());
    }
    Ok(current)
}

pub(crate) fn save_editor_config(
    runtime: &AppRuntime,
    id: &str,
    mut draft: InstanceConfigDraft,
) -> Result<ServerInstance, String> {
    let current = editable_instance(runtime, id)?;
    if current.status == ServerStatus::Running || current.pid.is_some() {
        // 保留旧进程的目录、端口和 RCON 凭据，直到该进程完成保存世界并退出。
        validate_mods(&draft.mods)?;
        draft.config = normalize_required_rcon_config(draft.config)?;
        let next = runtime.validate_config_metadata(id, &draft.config, &draft.details)?;
        if current.install_path != next.install_path
            || current.map_code != next.map_code
            || current.game_port != next.game_port
            || current.rcon_port != next.rcon_port
            || runtime.get_config(id)?.get("adminPassword") != draft.config.get("adminPassword")
        {
            runtime.defer_config(id, draft)?;
            return Ok(current);
        }
    }
    // 防火墙规则随启动、重启或安装更新一起核验，编辑端口时不提前开放端口。
    write_instance_config(runtime, id, draft).map(|(saved, _)| saved)
}

pub(crate) fn apply_pending_config(
    runtime: &AppRuntime,
    id: &str,
) -> Result<Option<ServerInstance>, String> {
    let Some(draft) = runtime.pending_config(id)? else {
        return Ok(None);
    };
    let _configuration = runtime.begin_configuration_operation()?;
    write_instance_config(runtime, id, draft).map(|(saved, _)| Some(saved))
}

pub(crate) fn apply_after_stop(app: &AppHandle, runtime: &AppRuntime, id: &str) {
    match apply_pending_config(runtime, id) {
        Ok(None) => {}
        Ok(Some(_)) => {
            let _ = publish_instance_config_changed(app, runtime, id, None);
        }
        Err(error) => {
            let _ = crate::command_events::emit_instance_log(
                app,
                runtime,
                "管理器",
                "warn",
                &format!("实例 {id} 已停止，应用待重启配置失败：{error}"),
            );
        }
    }
}

pub(crate) fn update_instance_mods_for_runtime(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance_id: &str,
    mods: Vec<ModItem>,
) -> Result<Vec<ModItem>, String> {
    validate_mods(&mods)?;
    if let Some(mut pending) = runtime.pending_config(instance_id)? {
        pending.mods = mods.clone();
        runtime.defer_config(instance_id, pending)?;
    } else {
        let config = runtime.get_config(instance_id)?;
        runtime.save_config_and_mods(instance_id, config, mods.clone(), &Default::default())?;
    }
    publish_instance_config_changed(app, runtime, instance_id, None)?;
    publish_instances_changed(app);
    Ok(mods)
}

pub(crate) fn update_instance_mods_with_operation_for_runtime(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance_id: &str,
    mods: Vec<ModItem>,
) -> Result<Vec<ModItem>, String> {
    let _configuration_operation = runtime.begin_configuration_operation()?;
    let _operation = runtime.begin_lifecycle_operation(instance_id)?;
    update_instance_mods_for_runtime(app, runtime, instance_id, mods)
}

pub(crate) fn check_mod_updates_for_runtime(mods: Vec<ModItem>) -> Result<Vec<ModItem>, String> {
    validate_mods(&mods)?;
    Ok(mods
        .into_iter()
        .map(|mut item| {
            if item.version.trim().is_empty() || item.version == "等待检测" {
                item.version = "本地校验通过".to_string();
            }
            item.update_available = Some(false);
            item
        })
        .collect())
}

#[tauri::command]
pub fn get_instance_config(
    runtime: State<'_, AppRuntime>,
    instance_id: String,
) -> Result<Value, String> {
    get_instance_config_for_runtime(runtime.inner(), &instance_id)
}

#[tauri::command]
pub fn get_instance_mods(
    runtime: State<'_, AppRuntime>,
    instance_id: String,
) -> Result<Vec<ModItem>, String> {
    get_instance_mods_for_runtime(runtime.inner(), &instance_id)
}

#[tauri::command(async)]
pub(crate) fn save_instance_config(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    instance_id: String,
    config: Value,
    mods: Vec<ModItem>,
    details: Option<InstanceDetailsEdits>,
    source_client_id: Option<String>,
) -> Result<SavedInstance, String> {
    save_config_with_operation_for_runtime(
        &app,
        runtime.inner(),
        &instance_id,
        InstanceConfigDraft::new(config, mods, details),
        source_client_id,
    )
}

#[tauri::command]
pub fn update_instance_mods(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    instance_id: String,
    mods: Vec<ModItem>,
) -> Result<Vec<ModItem>, String> {
    update_instance_mods_with_operation_for_runtime(&app, runtime.inner(), &instance_id, mods)
}

#[tauri::command]
pub fn check_mod_updates(mods: Vec<ModItem>) -> Result<Vec<ModItem>, String> {
    check_mod_updates_for_runtime(mods)
}

fn publish_instance_config_changed(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance_id: &str,
    source_client_id: Option<&str>,
) -> Result<(), String> {
    let instance = runtime.with_instance_details(runtime.get_instance(instance_id)?);
    let editor = editor_config(runtime, instance_id)?;
    publish_editor_snapshot(app, &instance, &editor, source_client_id)
}

fn publish_editor_snapshot(
    app: &AppHandle,
    instance: &ServerInstance,
    editor: &EditorConfig,
    source_client_id: Option<&str>,
) -> Result<(), String> {
    publish_sync_event(
        app,
        INSTANCE_CONFIG_CHANGED_EVENT,
        json!({
            "instanceId": instance.id,
            "sourceClientId": source_client_id,
            "instance": instance,
            "config": editor.draft.config,
            "mods": editor.draft.mods,
            "details": editor.draft.details,
            "pendingRestart": editor.pending_restart,
        }),
    )
}

fn publish_instances_changed(app: &AppHandle) {
    publish_sync_event_best_effort(app, INSTANCES_CHANGED_EVENT, json!({}));
}

fn publish_sync_event<T: Serialize>(
    app: &AppHandle,
    event_name: &str,
    payload: T,
) -> Result<(), String> {
    window_controls::publish_settings_changed_and_apply(app, event_name, payload)
}

fn publish_sync_event_best_effort<T: Serialize>(app: &AppHandle, event_name: &str, payload: T) {
    let _ = publish_sync_event(app, event_name, payload);
}

pub(crate) fn validate_mods(mods: &[ModItem]) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    for item in mods {
        if item.id.trim().is_empty() {
            return Err("MOD ID 不能为空".to_string());
        }
        if !item.id.chars().all(|ch| ch.is_ascii_digit()) {
            return Err(format!("MOD ID 只能包含数字：{}", item.id));
        }
        if !seen.insert(item.id.trim().to_string()) {
            return Err(format!("MOD ID 重复：{}", item.id));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mod_item(id: &str) -> ModItem {
        ModItem {
            id: id.to_string(),
            name: String::new(),
            version: String::new(),
            size: String::new(),
            enabled: true,
            update_available: None,
        }
    }

    #[test]
    fn 模组校验拒绝空_id_非数字和重复项() {
        assert!(validate_mods(&[mod_item("928708")]).is_ok());
        assert!(validate_mods(&[mod_item("")]).is_err());
        assert!(validate_mods(&[mod_item("abc")]).is_err());
        assert!(validate_mods(&[mod_item("928708"), mod_item("928708")]).is_err());
    }

    #[test]
    fn 本地模组检查会填充空版本并标记无更新() {
        let checked = check_mod_updates_for_runtime(vec![mod_item("928708")]).expect("检查模组");

        assert_eq!(checked[0].version, "本地校验通过");
        assert_eq!(checked[0].update_available, Some(false));
    }
}
