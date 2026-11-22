use crate::{
    app_state::AppRuntime,
    command_events::{emit_progress, emit_status},
    instance_config_commands,
    models::{JobProgress, ServerInstance, ServerStatus},
    server_log_events::{emit_server_console_log, emit_update_status_logs},
    server_version::{read_installed_server_version, with_current_server_version},
    steamcmd_update_runner::{UPDATE_CANCELLED_MESSAGE, run_steamcmd_update_with_retry},
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::{AppHandle, ipc::Channel};

const UPDATE_COMPLETED_MESSAGE: &str = "服务端安装/更新完成";

pub(crate) async fn install_or_update_instance_inner(
    app: AppHandle,
    runtime: AppRuntime,
    instance_id: String,
    progress: Channel<JobProgress>,
) -> Result<ServerInstance, String> {
    let instance = runtime.get_instance(&instance_id)?;
    if instance.status != ServerStatus::Stopped {
        return Err(format!(
            "{} 当前状态不是已停止，请先停止实例再安装/更新",
            instance.name
        ));
    }
    let update_operation = runtime.begin_update(&instance.id)?;
    let instance = runtime.get_instance(&instance_id)?;
    if instance.status != ServerStatus::Stopped {
        return Err(format!(
            "{} 的状态已发生变化，已取消安装/更新",
            instance.name
        ));
    }

    emit_update_status_logs(
        &app,
        &runtime,
        &instance.name,
        "info",
        "开始安装/更新服务端文件",
        None,
    )?;
    let result = run_install_update(
        &app,
        &runtime,
        &instance,
        &progress,
        update_operation.cancel_token(),
    )
    .await;
    match &result {
        Ok(updated) => emit_update_status_logs(
            &app,
            &runtime,
            &updated.name,
            "success",
            UPDATE_COMPLETED_MESSAGE,
            None,
        )?,
        Err(error) => {
            let (status, level, summary, detail) = if error == UPDATE_CANCELLED_MESSAGE {
                (
                    ServerStatus::Stopped,
                    "warn",
                    UPDATE_CANCELLED_MESSAGE,
                    None,
                )
            } else {
                (
                    ServerStatus::Error,
                    "error",
                    "服务端安装/更新失败",
                    Some(error.as_str()),
                )
            };
            let status_result =
                runtime.update_instance_status(&instance.id, status, detail.map(str::to_owned));
            emit_update_status_logs(&app, &runtime, &instance.name, level, summary, detail)?;
            status_result?;
        }
    }
    let _ = emit_status(&app, &runtime, &instance.id);
    result
}

async fn run_install_update(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance: &ServerInstance,
    progress: &Channel<JobProgress>,
    cancel: Arc<AtomicBool>,
) -> Result<ServerInstance, String> {
    runtime.update_instance_status(&instance.id, ServerStatus::Updating, None)?;
    emit_status(app, runtime, &instance.id)?;
    emit_progress(
        app,
        progress,
        &instance.id,
        "preparing",
        Some(5.0),
        "正在准备服务端安装/更新",
        None,
    )?;

    let settings = runtime.settings()?;
    let steamcmd = Path::new(&settings.steam_cmd_path).join("steamcmd.exe");
    if !steamcmd.is_file() {
        return Err(format!("SteamCMD 不存在：{}", steamcmd.display()));
    }
    let install_path = Path::new(&instance.install_path);
    std::fs::create_dir_all(install_path)
        .map_err(|error| format!("无法创建实例目录 {}：{error}", install_path.display()))?;
    let detail = run_steamcmd_update_with_retry(
        app,
        runtime,
        &steamcmd,
        install_path,
        progress,
        instance,
        Arc::clone(&cancel),
    )
    .await?;
    if cancel.load(Ordering::SeqCst) {
        return Err(UPDATE_CANCELLED_MESSAGE.to_string());
    }

    let mut updated = instance_config_commands::save_config_for_runtime(
        app,
        runtime,
        &instance.id,
        runtime.get_config(&instance.id)?,
        runtime.get_mods(&instance.id)?,
        emit_server_console_log,
    )?;
    updated.server_version = read_installed_server_version(install_path).unwrap_or_default();
    updated.version_state = "已安装/已更新".to_string();
    updated.status = ServerStatus::Stopped;
    updated.last_error = None;
    let updated = runtime.upsert_instance(updated)?;
    let _ = emit_progress(
        app,
        progress,
        &updated.id,
        "completed",
        Some(100.0),
        UPDATE_COMPLETED_MESSAGE,
        Some(detail),
    );
    Ok(with_current_server_version(updated))
}
