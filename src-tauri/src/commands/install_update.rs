use crate::{
    app_state::AppRuntime,
    command_events::{emit_progress, emit_status},
    instance_config_commands,
    models::{InstanceConfigDraft, JobProgress, ServerInstance, ServerStatus},
    server_log_events::{emit_instance_status_logs, emit_server_console_log},
    server_version::read_installed_server_version,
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

mod startup;
pub(crate) use startup::check_updates_on_start;
#[cfg(test)]
mod tests;

pub(crate) async fn install_or_update_instance_inner(
    app: AppHandle,
    runtime: AppRuntime,
    instance_id: String,
    progress: Channel<JobProgress>,
) -> Result<ServerInstance, String> {
    let (instance, operation) = runtime.begin_instance_update(&instance_id)?;
    install_instance_files(
        &app,
        &runtime,
        &instance,
        &progress,
        operation.cancel_token(),
    )
    .await
}

async fn install_instance_files(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance: &ServerInstance,
    progress: &Channel<JobProgress>,
    cancel: Arc<AtomicBool>,
) -> Result<ServerInstance, String> {
    emit_instance_status_logs(
        app,
        runtime,
        &instance.name,
        "info",
        "开始安装/更新服务端文件",
        None,
    )?;
    let result = run_install_update(app, runtime, instance, progress, cancel).await;
    match &result {
        Ok(updated) => emit_instance_status_logs(
            app,
            runtime,
            &updated.name,
            "success",
            UPDATE_COMPLETED_MESSAGE,
            Some(&format!(
                "本机服务端版本：{}",
                if updated.server_version.is_empty() {
                    "未识别"
                } else {
                    &updated.server_version
                }
            )),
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
            emit_instance_status_logs(app, runtime, &instance.name, level, summary, detail)?;
            status_result?;
        }
    }
    let _ = emit_status(app, runtime, &instance.id);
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

    let updated = instance_config_commands::save_config_for_runtime(
        app,
        runtime,
        &instance.id,
        InstanceConfigDraft::new(
            runtime.get_config(&instance.id)?,
            runtime.get_mods(&instance.id)?,
            None,
        ),
        None,
        emit_server_console_log,
    )?;
    let updated = record_updated_version(runtime, updated)?;
    let _ = emit_progress(
        app,
        progress,
        &updated.id,
        "completed",
        Some(100.0),
        UPDATE_COMPLETED_MESSAGE,
        Some(detail),
    );
    Ok(runtime.with_instance_details(updated))
}

fn record_updated_version(
    runtime: &AppRuntime,
    mut instance: ServerInstance,
) -> Result<ServerInstance, String> {
    instance.server_version =
        read_installed_server_version(Path::new(&instance.install_path)).unwrap_or_default();
    instance.version_state = "已安装/已更新".to_string();
    instance.status = ServerStatus::Stopped;
    instance.pid = None;
    instance.last_error = None;
    runtime.upsert_instance(instance)
}
