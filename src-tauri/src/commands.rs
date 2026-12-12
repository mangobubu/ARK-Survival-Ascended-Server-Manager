mod install_update;
mod open_paths;

pub(crate) use install_update::{check_updates_on_start, install_or_update_instance_inner};
pub(crate) use open_paths::open_directory;

use crate::{
    app_state::AppRuntime,
    ark_config,
    command_events::{
        emit_instance_log, publish_instances_changed, publish_sync_event_best_effort,
    },
    models::{
        AddInstancePayload, DuplicateInstancePayload, InstanceConfigDraft, InstanceDetailsEdits,
        JobProgress, LogSource, ModItem, ServerInstance, ServerLogKind,
    },
    path_security,
    server_lifecycle::{
        apply_instance_config_and_restart_for_runtime, refresh_status_for_runtime,
        restart_instance_for_runtime, start_instance_for_runtime, stop_instance_for_runtime,
    },
    server_rcon,
    sync_events::{
        ADD_INSTANCE_CREATED_EVENT, INSTANCE_DELETED_EVENT, LOGS_CLEARED_EVENT, LOGS_RESET_EVENT,
    },
    windows_firewall,
};
use serde_json::{Value, json};
use std::path::Path;
use tauri::{AppHandle, State, ipc::Channel};

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LogClearScope {
    pub(crate) source: LogSource,
    pub(crate) instance: Option<String>,
    pub(crate) server_log_kind: Option<ServerLogKind>,
}

#[tauri::command]
pub fn create_instance(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    payload: AddInstancePayload,
) -> Result<ServerInstance, String> {
    let auto_install = payload.auto_install;
    let instance = runtime.create_instance(payload)?;
    Ok(finish_created_instance(
        &app,
        &runtime,
        instance,
        auto_install,
        true,
    ))
}

#[tauri::command]
pub fn duplicate_instance(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    source_id: String,
    payload: DuplicateInstancePayload,
) -> Result<ServerInstance, String> {
    let (instance, auto_install) = runtime.duplicate_instance(&source_id, payload)?;
    Ok(finish_created_instance(
        &app,
        &runtime,
        instance,
        auto_install,
        true,
    ))
}

pub(crate) fn finish_created_instance(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance: ServerInstance,
    auto_install: bool,
    configure_firewall: bool,
) -> ServerInstance {
    let instance = runtime.with_instance_details(instance);
    let _ = emit_instance_created_log(app, runtime, &instance);
    if configure_firewall {
        match windows_firewall::ensure_instance_firewall_rules(&instance) {
            Ok(rules) if !rules.is_empty() => {
                let detail = windows_firewall::format_rule_summaries(&rules);
                let _ = emit_instance_log(
                    app,
                    runtime,
                    &instance.name,
                    "success",
                    &format!("Windows 防火墙规则已确认：{detail}"),
                );
            }
            Err(error) => {
                let _ = emit_instance_log(
                    app,
                    runtime,
                    &instance.name,
                    "warn",
                    &format!("实例已创建，配置 Windows 防火墙规则失败：{error}"),
                );
            }
            Ok(_) => {}
        }
    }
    publish_created_instance(app, runtime, &instance, auto_install);
    instance
}

fn publish_created_instance(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance: &ServerInstance,
    auto_install: bool,
) {
    publish_sync_event_best_effort(
        app,
        ADD_INSTANCE_CREATED_EVENT,
        json!({
            "instance": instance,
            "autoInstall": auto_install,
        }),
    );
    publish_instances_changed(app);
    if auto_install && let Err(error) = install_update::enqueue_install(app, runtime, &instance.id)
    {
        let _ = emit_instance_log(
            app,
            runtime,
            &instance.name,
            "error",
            &format!("未能提交安装/更新：{error}"),
        );
    }
}

#[tauri::command]
pub async fn apply_instance_config(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    instance_id: String,
    config: Value,
    mods: Vec<ModItem>,
    details: Option<InstanceDetailsEdits>,
    source_client_id: Option<String>,
) -> Result<ServerInstance, String> {
    let runtime = runtime.inner().clone();
    apply_instance_config_and_restart_for_runtime(
        app,
        runtime,
        instance_id,
        InstanceConfigDraft::new(config, mods, details),
        source_client_id,
    )
    .await
}

#[tauri::command]
pub async fn install_or_update_instance(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    instance_id: String,
    progress: Channel<JobProgress>,
) -> Result<ServerInstance, String> {
    let runtime = runtime.inner().clone();
    install_or_update_instance_inner(app, runtime, instance_id, progress).await
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateSubmissionError {
    instance_id: String,
    error: String,
}

pub(crate) fn enqueue_instance_updates_for_runtime(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance_ids: Vec<String>,
) -> Vec<UpdateSubmissionError> {
    instance_ids
        .into_iter()
        .filter_map(|instance_id| {
            install_update::enqueue_install(app, runtime, &instance_id)
                .err()
                .map(|error| UpdateSubmissionError { instance_id, error })
        })
        .collect()
}

#[tauri::command]
pub(crate) async fn enqueue_instance_updates(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    instance_ids: Vec<String>,
) -> Result<Vec<UpdateSubmissionError>, String> {
    Ok(enqueue_instance_updates_for_runtime(
        &app,
        runtime.inner(),
        instance_ids,
    ))
}

#[tauri::command]
pub async fn start_instance(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    instance_id: String,
) -> Result<ServerInstance, String> {
    let runtime = runtime.inner().clone();
    start_instance_for_runtime(app, runtime, instance_id).await
}

#[tauri::command]
pub async fn stop_instance(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    instance_id: String,
) -> Result<ServerInstance, String> {
    let runtime = runtime.inner().clone();
    stop_instance_for_runtime(app, runtime, instance_id)
}

#[tauri::command]
pub async fn restart_instance(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    instance_id: String,
) -> Result<ServerInstance, String> {
    let runtime = runtime.inner().clone();
    restart_instance_for_runtime(app, runtime, instance_id).await
}

#[tauri::command]
pub async fn refresh_instance_status(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    instance_id: String,
) -> Result<ServerInstance, String> {
    let runtime = runtime.inner().clone();
    refresh_status_for_runtime(&app, &runtime, &instance_id).await
}

#[tauri::command]
pub async fn execute_rcon_command(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    instance_id: String,
    command: String,
) -> Result<String, String> {
    let runtime = runtime.inner().clone();
    server_rcon::execute_rcon_command(&app, &runtime, instance_id, command).await
}

#[tauri::command]
pub(crate) async fn query_rcon_history(
    runtime: State<'_, AppRuntime>,
    instance_id: String,
    cursor: Option<crate::rcon_history::Cursor>,
    direction: Option<crate::rcon_history::Direction>,
) -> Result<server_rcon::History, String> {
    server_rcon::history(&runtime, &instance_id, cursor.as_ref(), direction)
}

#[tauri::command]
pub(crate) async fn clear_rcon_history(
    runtime: State<'_, AppRuntime>,
    instance_id: String,
) -> Result<(), String> {
    server_rcon::clear_history(&runtime, &instance_id)
}

#[tauri::command]
pub(crate) fn query_logs(
    runtime: State<'_, AppRuntime>,
    limit: Option<usize>,
    cursor: Option<crate::app_state::LogCursor>,
) -> Result<crate::app_state::LogUpdate, String> {
    runtime.sync_logs(limit, cursor)
}

#[tauri::command]
pub fn clear_logs(app: AppHandle, runtime: State<'_, AppRuntime>) -> Result<(), String> {
    runtime.clear_logs()?;
    publish_sync_event_best_effort(&app, LOGS_RESET_EVENT, json!({}));
    Ok(())
}

#[tauri::command]
pub fn clear_scoped_logs(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    source: LogSource,
    instance: Option<String>,
    server_log_kind: Option<ServerLogKind>,
) -> Result<(), String> {
    runtime.clear_logs_by_scope(source.clone(), instance.as_deref(), server_log_kind.clone())?;
    publish_sync_event_best_effort(
        &app,
        LOGS_CLEARED_EVENT,
        LogClearScope {
            source,
            instance,
            server_log_kind,
        },
    );
    Ok(())
}

#[tauri::command]
pub fn delete_instance(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    instance_id: String,
) -> Result<ServerInstance, String> {
    let removed = runtime.delete_instance(&instance_id)?;
    emit_instance_log(
        &app,
        runtime.inner(),
        &removed.name,
        "warn",
        &format!("已删除实例记录，实例文件仍保留在：{}", removed.install_path),
    )?;
    publish_sync_event_best_effort(&app, INSTANCE_DELETED_EVENT, removed.clone());
    publish_instances_changed(&app);
    Ok(removed)
}

fn emit_instance_created_log(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance: &ServerInstance,
) -> Result<(), String> {
    let config_dir = ark_config::config_dir(instance);
    emit_instance_log(
        app,
        runtime,
        &instance.name,
        "success",
        &format!(
            "已创建服务器实例，初始 ARK 配置已写入：{}、{}、{}",
            config_dir.join("GameUserSettings.ini").to_string_lossy(),
            config_dir.join("Game.ini").to_string_lossy(),
            config_dir.join("Engine.ini").to_string_lossy()
        ),
    )
}

#[tauri::command]
pub fn open_instance_directory(
    runtime: State<'_, AppRuntime>,
    instance_id: String,
) -> Result<(), String> {
    let instance = runtime.get_instance(&instance_id)?;
    let path = Path::new(&instance.install_path);
    if !path.exists() {
        return Err(format!("实例目录不存在：{}", path.display()));
    }
    let path = path_security::ensure_managed_path_allowed(&runtime, path)?;
    open_directory(&path)
}

#[tauri::command]
pub fn open_directory_path(runtime: State<'_, AppRuntime>, path: String) -> Result<(), String> {
    let path = Path::new(&path);
    let path = path_security::ensure_managed_path_allowed(&runtime, path)?;
    if !path.exists() {
        return Err(format!("目录不存在：{}", path.display()));
    }
    if !path.is_dir() {
        return Err(format!("不是可打开的目录：{}", path.display()));
    }
    open_directory(&path)
}

pub async fn handle_web_invoke(
    app: AppHandle,
    runtime: AppRuntime,
    command: String,
    args: Value,
    high_risk_confirmed: bool,
) -> Result<Value, String> {
    crate::commands_web::handle_web_invoke(app, runtime, command, args, high_risk_confirmed).await
}
#[cfg(test)]
mod tests;
