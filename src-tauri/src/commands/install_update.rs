use crate::{
    app_state::{AppRuntime, UpdateOperationGuard},
    command_events::{emit_progress, emit_status},
    instance_config_commands,
    models::{InstanceConfigDraft, JobProgress, ServerInstance, ServerStatus},
    server_log_events::{emit_instance_status_logs, emit_server_console_log},
    server_version::{
        read_installed_server_version,
        steam::{installed_build_id, invalidate_outdated_build},
    },
    steamcmd::{sync_update_manifests, worker_executable},
    steamcmd_update_runner::{UPDATE_CANCELLED_MESSAGE, run_steamcmd_update_with_retry},
};
use std::{
    num::NonZeroU32,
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
    schedule_install(&app, &runtime, instance, operation, progress)?
        .await
        .map_err(|error| format!("更新任务异常结束：{error}"))?
}

pub(super) fn enqueue_install(
    app: &AppHandle,
    runtime: &AppRuntime,
    id: &str,
) -> Result<(), String> {
    let (instance, operation) = runtime.begin_instance_update(id)?;
    schedule_install(app, runtime, instance, operation, Channel::new(|_| Ok(())))?;
    Ok(())
}

fn schedule_install(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance: ServerInstance,
    operation: UpdateOperationGuard,
    progress: Channel<JobProgress>,
) -> Result<tauri::async_runtime::JoinHandle<Result<ServerInstance, String>>, String> {
    let mut grant = operation.request_slot(&instance.install_path);
    let immediate = grant.try_recv().ok();
    if immediate.is_none() {
        runtime.update_instance_status(&instance.id, ServerStatus::Queued, None)?;
        let _ = emit_status(app, runtime, &instance.id);
    }
    let app = app.clone();
    let runtime = runtime.clone();
    Ok(tauri::async_runtime::spawn(async move {
        let mut previous_build = None;
        let result = async {
            let slot = match immediate {
                Some(slot) => slot,
                None => grant
                    .await
                    .map_err(|_| UPDATE_CANCELLED_MESSAGE.to_string())?,
            };
            let cancel = operation.cancel_token();
            if cancel.load(Ordering::SeqCst) {
                return Err(UPDATE_CANCELLED_MESSAGE.to_string());
            }
            previous_build = installed_build_id(Path::new(&instance.install_path));
            run_install_update(&app, &runtime, &instance, &progress, cancel, slot).await
        }
        .await;
        finish_install(&app, &runtime, &instance, previous_build, &result)?;
        result
    }))
}

fn build_summary(previous: Option<NonZeroU32>, installed: Option<NonZeroU32>) -> String {
    match (previous, installed) {
        (Some(old), Some(new)) if old == new => {
            format!("服务端校验完成，Steam BuildID 未变（{new}）")
        }
        (Some(old), Some(new)) => format!("服务端更新完成，Steam BuildID {old} → {new}"),
        (None, Some(new)) => format!("{UPDATE_COMPLETED_MESSAGE}，Steam BuildID {new}"),
        (_, None) => format!("{UPDATE_COMPLETED_MESSAGE}，未能确认本机 Steam BuildID"),
    }
}

fn finish_install(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance: &ServerInstance,
    previous_build: Option<NonZeroU32>,
    result: &Result<ServerInstance, String>,
) -> Result<(), String> {
    match result {
        Ok(updated) => {
            let installed = installed_build_id(Path::new(&updated.install_path));
            invalidate_outdated_build(installed);
            let version = if updated.server_version.is_empty() {
                "未识别"
            } else {
                &updated.server_version
            };
            emit_instance_status_logs(
                app,
                runtime,
                &updated.name,
                "success",
                &build_summary(previous_build, installed),
                Some(&format!("本机服务端版本：{version}")),
            )?;
        }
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
    Ok(())
}

async fn run_install_update(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance: &ServerInstance,
    progress: &Channel<JobProgress>,
    cancel: Arc<AtomicBool>,
    slot: usize,
) -> Result<ServerInstance, String> {
    runtime.update_instance_status(&instance.id, ServerStatus::Updating, None)?;
    emit_status(app, runtime, &instance.id)?;
    emit_instance_status_logs(
        app,
        runtime,
        &instance.name,
        "info",
        "开始安装/更新服务端文件",
        None,
    )?;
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
    let install_path = Path::new(&instance.install_path);
    let root = Path::new(&settings.steam_cmd_path);
    let steamcmd = worker_executable(root, slot, &cancel).await?;
    let copied_manifests = sync_update_manifests(root, &steamcmd, install_path).await?;
    if cancel.load(Ordering::SeqCst) {
        return Err(UPDATE_CANCELLED_MESSAGE.to_string());
    }
    if copied_manifests > 0 {
        let _ = emit_server_console_log(
            app,
            runtime,
            &instance.name,
            "info",
            &format!("已从本机 SteamCMD 缓存补齐 {copied_manifests} 份更新所需的内容清单"),
        );
    }
    std::fs::create_dir_all(install_path)
        .map_err(|error| format!("无法创建实例目录 {}：{error}", install_path.display()))?;
    let result = run_steamcmd_update_with_retry(
        app,
        runtime,
        &steamcmd,
        install_path,
        progress,
        instance,
        Arc::clone(&cancel),
    )
    .await;
    // 安装中断也可能已替换部分文件，下一次展示须重新校验。
    runtime.invalidate_server_version(install_path);
    let detail = result?;
    if cancel.load(Ordering::SeqCst) {
        return Err(UPDATE_CANCELLED_MESSAGE.to_string());
    }
    // 保存新安装的构建清单，供下一次升级或换槽使用。
    if let Err(error) = sync_update_manifests(root, &steamcmd, install_path).await {
        let _ = emit_server_console_log(
            app,
            runtime,
            &instance.name,
            "warn",
            &format!("服务端文件已更新，缓存新版本内容清单失败：{error}"),
        );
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
