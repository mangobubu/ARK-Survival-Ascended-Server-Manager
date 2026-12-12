use crate::{
    app_state::{AppRuntime, normalize_required_rcon_config},
    ark_config,
    asa_server_process::ProcessHandle,
    command_events::{InstanceLogEmitter, emit_instance_log, emit_status},
    instance_config_commands,
    models::{InstanceConfigDraft, ServerInstance, ServerStatus},
    server_lifecycle::{start_instance_after_config_saved, start_instance_task},
    server_lifecycle_monitor::bool_from_config,
    server_log_events::emit_server_console_log,
    server_rcon::execute_recorded,
    steamcmd_process::{kill_process_tree, process_is_running},
};
use std::time::Duration;
use tauri::AppHandle;
use tokio::time::{Instant, timeout};

const FORCE_STOP_TIMEOUT: Duration = Duration::from_secs(10);
const UPDATE_CANCEL_TIMEOUT: Duration = Duration::from_secs(30);

enum StopPreparation {
    AlreadyStopped(ServerInstance),
    Pending {
        previous_status: ServerStatus,
        updated: ServerInstance,
    },
}

fn stop_log_emitter(previous_status: &ServerStatus) -> InstanceLogEmitter {
    match previous_status {
        ServerStatus::Updating => emit_server_console_log,
        _ => emit_instance_log,
    }
}

pub(crate) fn stop_instance_for_runtime(
    app: AppHandle,
    runtime: AppRuntime,
    instance_id: String,
) -> Result<ServerInstance, String> {
    let operation = runtime.begin_stop_operation(&instance_id)?;
    let (stop_from_status, updated) = match prepare_instance_stop(
        &app,
        &runtime,
        &instance_id,
        "停止请求已提交，后台正在停止实例",
    )? {
        StopPreparation::AlreadyStopped(instance) => {
            return Ok(runtime.with_instance_details(instance));
        }
        StopPreparation::Pending {
            previous_status,
            updated,
        } => (previous_status, updated),
    };

    let task_app = app.clone();
    let task_runtime = runtime.clone();
    let task_instance_id = instance_id.clone();
    tokio::spawn(async move {
        let _operation = operation;
        if let Err(error) = stop_instance_task(
            task_app.clone(),
            task_runtime.clone(),
            task_instance_id.clone(),
            &stop_from_status,
        )
        .await
        {
            record_stop_failure(
                &task_app,
                &task_runtime,
                &task_instance_id,
                &stop_from_status,
                &error,
                "后台停止实例失败",
            );
        } else {
            instance_config_commands::apply_after_stop(&task_app, &task_runtime, &task_instance_id);
        }
    });

    Ok(runtime.with_instance_details(updated))
}

fn prepare_instance_stop(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance_id: &str,
    message: &str,
) -> Result<StopPreparation, String> {
    let instance = runtime.get_instance(instance_id)?;
    let update_running = runtime.cancel_update(instance_id)?;
    if instance.status == ServerStatus::Stopped {
        let has_tracked_process = runtime.lock_processes()?.contains_key(instance_id);
        let persisted_process_running = instance
            .pid
            .map(process_is_running)
            .transpose()?
            .unwrap_or(false);
        if !update_running && !has_tracked_process && !persisted_process_running {
            let instance = if instance.pid.is_some() {
                runtime.set_instance_pid(instance_id, None, ServerStatus::Stopped)?
            } else {
                instance
            };
            return Ok(StopPreparation::AlreadyStopped(instance));
        }
    }

    let previous_status = if update_running {
        ServerStatus::Updating
    } else {
        instance.status.clone()
    };
    let updated = runtime.update_instance_status(instance_id, ServerStatus::Stopping, None)?;
    let emit_log = stop_log_emitter(&previous_status);
    let _ = emit_log(app, runtime, &instance.name, "warn", message);
    let _ = emit_status(app, runtime, instance_id);
    Ok(StopPreparation::Pending {
        previous_status,
        updated,
    })
}

fn record_stop_failure(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance_id: &str,
    previous_status: &ServerStatus,
    error: &str,
    prefix: &str,
) {
    let instance_name = runtime
        .get_instance(instance_id)
        .map(|instance| instance.name)
        .unwrap_or_else(|_| instance_id.to_string());
    let _ =
        runtime.update_instance_status(instance_id, ServerStatus::Error, Some(error.to_string()));
    let emit_log = stop_log_emitter(previous_status);
    let _ = emit_log(
        app,
        runtime,
        &instance_name,
        "error",
        &format!("{prefix}：{error}"),
    );
    let _ = emit_status(app, runtime, instance_id);
}

async fn stop_instance_task(
    app: AppHandle,
    runtime: AppRuntime,
    instance_id: String,
    stop_from_status: &ServerStatus,
) -> Result<ServerInstance, String> {
    let instance = runtime.get_instance(&instance_id)?;
    if stop_from_status == &ServerStatus::Updating {
        if runtime.is_update_running(&instance_id)? {
            emit_server_console_log(
                &app,
                &runtime,
                &instance.name,
                "warn",
                "正在取消安装/更新任务",
            )?;
            let cancel_started_at = Instant::now();
            loop {
                if !runtime.is_update_running(&instance_id)? {
                    break;
                }
                if cancel_started_at.elapsed() >= UPDATE_CANCEL_TIMEOUT {
                    return Err(format!(
                        "等待安装/更新任务取消超时（{} 秒），已中止后续操作",
                        UPDATE_CANCEL_TIMEOUT.as_secs()
                    ));
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }

        let updated = runtime.set_instance_pid(&instance_id, None, ServerStatus::Stopped)?;
        emit_status(&app, &runtime, &instance_id)?;
        return Ok(runtime.with_instance_details(updated));
    }

    let tracked = runtime.lock_processes()?.contains_key(&instance_id);
    #[cfg(windows)]
    let mut recovered = if !tracked && let Some(pid) = instance.pid {
        let server = ark_config::server_executable(&instance).unwrap_or_else(|| {
            ark_config::asa_server_executable(std::path::Path::new(&instance.install_path))
        });
        let expected = runtime.server_session(&instance_id)?.map(|s| s.started_at);
        crate::asa_server_process::TrackedServerProcess::recover(pid, &server, expected)?
    } else {
        None
    };
    #[cfg(not(windows))]
    let mut recovered: Option<crate::asa_server_process::TrackedServerProcess> = None;
    if !tracked && recovered.is_none() {
        if instance
            .pid
            .map(process_is_running)
            .transpose()?
            .unwrap_or(false)
        {
            return Err("实例进程身份不匹配，无法安全停止".into());
        }
        let updated = runtime.set_instance_pid(&instance_id, None, ServerStatus::Stopped)?;
        emit_status(&app, &runtime, &instance_id)?;
        return Ok(runtime.with_instance_details(updated));
    }
    let config = runtime.get_config(&instance_id)?;
    if bool_from_config(&config, "saveOnStop", true) {
        match execute_recorded(&runtime, &instance, &config, "saveworld").await {
            Ok(_) => {
                emit_instance_log(
                    &app,
                    &runtime,
                    &instance.name,
                    "success",
                    "RCON 已执行 saveworld",
                )?;
            }
            Err(error) => {
                emit_instance_log(
                    &app,
                    &runtime,
                    &instance.name,
                    "warn",
                    &format!("RCON 保存失败，将继续停止进程：{error}"),
                )?;
            }
        }
        let _ = execute_recorded(&runtime, &instance, &config, "doexit").await;
        tokio::time::sleep(Duration::from_secs(3)).await;
    }

    let mut child = {
        let mut processes = runtime.lock_processes()?;
        processes.remove(&instance_id)
    };
    if let Some(process) = child.as_mut().or(recovered.as_mut())
        && let Err(error) = stop_tracked_process(&mut process.handle).await
    {
        if let Some(process) = child.or(recovered) {
            runtime
                .lock_processes()?
                .insert(instance_id.clone(), process);
        }
        return Err(error);
    }

    // 进程已退出且已从监控表移除，独占续读最后一批操作，包括未换行的末尾记录。
    if let Some(session) = runtime.server_session(&instance_id)? {
        crate::server_log_reader::InstanceLogReader::new(&runtime, &instance, session)
            .drain(&runtime, &instance_id, |batch| {
                batch.publish(&app, &runtime, &instance_id)
            })
            .await;
    }
    emit_instance_log(&app, &runtime, &instance.name, "warn", "实例已停止")?;
    let updated = runtime.set_instance_pid(&instance_id, None, ServerStatus::Stopped)?;
    emit_status(&app, &runtime, &instance_id)?;
    Ok(runtime.with_instance_details(updated))
}

async fn stop_tracked_process(child: &mut ProcessHandle) -> Result<(), String> {
    match child.try_wait() {
        Ok(Some(_)) => return Ok(()),
        Ok(None) => {}
        Err(error) => return Err(format!("检查服务端进程状态失败：{error}")),
    }

    let pid = child.id();
    let tree_kill_error = if let Some(pid) = pid {
        kill_process_tree(pid).await.err()
    } else {
        Some("服务端进程缺少 PID".to_string())
    };

    #[cfg(windows)]
    if let ProcessHandle::Recovered { .. } = child {
        return tree_kill_error.map_or(Ok(()), Err);
    }
    let ProcessHandle::Spawned(child) = child else {
        unreachable!()
    };
    if tree_kill_error.is_some() {
        timeout(FORCE_STOP_TIMEOUT, child.kill())
            .await
            .map_err(|_| "直接终止服务端进程超时".to_string())?
            .map_err(|error| {
                format!(
                    "无法直接终止服务端进程：{error}；{}",
                    tree_kill_error.as_deref().unwrap_or_default()
                )
            })?;
    }

    timeout(FORCE_STOP_TIMEOUT, child.wait())
        .await
        .map_err(|_| "等待服务端进程退出超时".to_string())?
        .map_err(|error| format!("等待服务端进程退出失败：{error}"))?;
    Ok(())
}

async fn stop_instance_before_restart(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance_id: &str,
) -> Result<(), String> {
    let previous_status = match prepare_instance_stop(
        app,
        runtime,
        instance_id,
        "正在停止实例，确认服务端进程退出后将重新启动",
    )? {
        StopPreparation::AlreadyStopped(_) => return Ok(()),
        StopPreparation::Pending {
            previous_status, ..
        } => previous_status,
    };

    if let Err(error) = stop_instance_task(
        app.clone(),
        runtime.clone(),
        instance_id.to_string(),
        &previous_status,
    )
    .await
    {
        record_stop_failure(
            app,
            runtime,
            instance_id,
            &previous_status,
            &error,
            "停止实例失败，已取消重新启动",
        );
        return Err(error);
    }
    Ok(())
}

pub(crate) async fn restart_instance_for_runtime(
    app: AppHandle,
    runtime: AppRuntime,
    instance_id: String,
) -> Result<ServerInstance, String> {
    let _operation = runtime.begin_lifecycle_operation(&instance_id)?;
    let mut draft = instance_config_commands::editor_config(&runtime, &instance_id)?.draft;
    draft.config = normalize_required_rcon_config(draft.config)?;
    instance_config_commands::validate_mods(&draft.mods)?;
    validate_restart_target(&runtime, &instance_id, &draft)?;
    stop_instance_before_restart(&app, &runtime, &instance_id).await?;
    start_instance_task(app, runtime, instance_id).await
}

fn validate_restart_target(
    runtime: &AppRuntime,
    instance_id: &str,
    draft: &InstanceConfigDraft,
) -> Result<(), String> {
    let target = runtime.validate_config_metadata(instance_id, &draft.config, &draft.details)?;
    ark_config::server_executable(&target).ok_or_else(|| {
        format!(
            "未找到 ASA 服务端可执行文件，请先安装/更新实例：{}",
            target.install_path
        )
    })?;
    Ok(())
}

pub(crate) async fn apply_instance_config_and_restart_for_runtime(
    app: AppHandle,
    runtime: AppRuntime,
    instance_id: String,
    mut draft: InstanceConfigDraft,
    source_client_id: Option<String>,
) -> Result<ServerInstance, String> {
    draft.config = normalize_required_rcon_config(draft.config)?;
    instance_config_commands::validate_mods(&draft.mods)?;
    let _configuration_operation = runtime.begin_configuration_operation()?;
    let _operation = runtime.begin_lifecycle_operation(&instance_id)?;
    validate_restart_target(&runtime, &instance_id, &draft)?;

    stop_instance_before_restart(&app, &runtime, &instance_id).await?;
    instance_config_commands::save_config_for_runtime(
        &app,
        &runtime,
        &instance_id,
        draft,
        source_client_id.as_deref(),
        emit_instance_log,
    )?;
    start_instance_after_config_saved(app, runtime, instance_id).await
}
