use super::{start_instance_task, stop_instance_for_runtime};
use crate::{
    app_state::{AppRuntime, ServerSession},
    ark_config,
    asa_server_process::TrackedServerProcess,
    command_events::emit_instance_log,
    models::{ServerInstance, ServerStatus},
    server_lifecycle_monitor::{should_auto_restart_after_crash, supervise_instance},
    server_log_reader::LogFileCursors,
};
use std::{
    path::Path,
    time::{Duration, UNIX_EPOCH},
};
use tauri::AppHandle;

enum Recovery {
    Attached(ServerSession),
    AlreadyTracked,
    Absent(Option<ServerSession>),
}

#[cfg(test)]
mod tests;

// 在开放 Web 管理、运行启动更新前完成身份核验。接管路径不会执行启动命令或清理日志。
pub(crate) async fn recover_running_instances(
    app: &AppHandle,
    runtime: &AppRuntime,
) -> Result<(), String> {
    for instance in runtime.list_instances()? {
        if !matches!(
            instance.status,
            ServerStatus::Running | ServerStatus::Starting | ServerStatus::Stopping
        ) && instance.pid.is_none()
        {
            continue;
        }
        if let Err(error) = recover_one(app, runtime, &instance).await {
            runtime.set_recovery_error(&instance.id, Some(&error))?;
            let _ = emit_instance_log(
                app,
                runtime,
                &instance.name,
                "error",
                &format!("接管服务端失败：{error}"),
            );
            let (app, runtime) = (app.clone(), runtime.clone());
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    let Ok(current) = runtime.get_instance(&instance.id) else {
                        return;
                    };
                    match recover_one(&app, &runtime, &current).await {
                        Ok(()) => {
                            let _ = crate::command_events::emit_status(&app, &runtime, &current.id);
                            return;
                        }
                        Err(error) => {
                            let _ = runtime.set_recovery_error(&current.id, Some(&error));
                        }
                    }
                }
            });
        }
    }
    Ok(())
}

async fn recover_one(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance: &ServerInstance,
) -> Result<(), String> {
    let result = attach_saved_process(runtime, instance)?;
    runtime.set_recovery_error(&instance.id, None)?;
    match result {
        Recovery::Attached(session) => {
            supervise_instance(app, runtime, instance, session);
            let _ = emit_instance_log(
                app,
                runtime,
                &instance.name,
                "info",
                &format!(
                    "已接管原服务端进程 PID {}，继续采集日志和监控进程",
                    runtime.get_instance(&instance.id)?.pid.unwrap_or_default()
                ),
            );
            if instance.status == ServerStatus::Stopping {
                stop_instance_for_runtime(app.clone(), runtime.clone(), instance.id.clone())?;
            }
        }
        Recovery::AlreadyTracked => {}
        Recovery::Absent(saved) => {
            if let Some(session) = saved {
                let mut reader =
                    crate::server_log_reader::InstanceLogReader::new(runtime, instance, session);
                reader
                    .drain(runtime, &instance.id, |batch| {
                        batch.publish(app, runtime, &instance.id)
                    })
                    .await;
            }
            let restart = instance.status == ServerStatus::Running
                && should_auto_restart_after_crash(runtime, instance);
            runtime.set_instance_pid(&instance.id, None, ServerStatus::Stopped)?;
            let _ = emit_instance_log(
                app,
                runtime,
                &instance.name,
                "warn",
                "管理器离线期间原服务端进程已退出，已清除旧 PID",
            );
            if restart {
                let operation = runtime.begin_lifecycle_operation(&instance.id)?;
                let (app, runtime, id, name) = (
                    app.clone(),
                    runtime.clone(),
                    instance.id.clone(),
                    instance.name.clone(),
                );
                tauri::async_runtime::spawn(async move {
                    let _operation = operation;
                    let _ = emit_instance_log(
                        &app,
                        &runtime,
                        &name,
                        "warn",
                        "按崩溃重启设置重新启动离线期间退出的实例",
                    );
                    if let Err(error) = start_instance_task(app.clone(), runtime.clone(), id).await
                    {
                        let _ = emit_instance_log(&app, &runtime, &name, "error", &error);
                    }
                });
            }
        }
    }
    Ok(())
}

fn attach_saved_process(
    runtime: &AppRuntime,
    instance: &ServerInstance,
) -> Result<Recovery, String> {
    if runtime.lock_processes()?.contains_key(&instance.id) {
        return Ok(Recovery::AlreadyTracked);
    }
    let saved = runtime.server_session(&instance.id)?;
    let server = ark_config::server_executable(instance)
        .unwrap_or_else(|| ark_config::asa_server_executable(Path::new(&instance.install_path)));
    let expected = saved.as_ref().map(|s| s.started_at);
    let process = match instance.pid {
        Some(pid) => {
            let process = TrackedServerProcess::recover(pid, &server, expected)?;
            if process.is_none() && TrackedServerProcess::find_pending(&server, None)?.is_some() {
                return Err(
                    "原 PID 身份不匹配，但安装目录中仍有服务端运行，请核对该实例的进程".into(),
                );
            }
            process
        }
        None if instance.status == ServerStatus::Starting => {
            TrackedServerProcess::find_pending(&server, expected)?
        }
        None => None,
    };
    let Some(process) = process else {
        return Ok(Recovery::Absent(saved));
    };
    // 旧版没有保存内核创建时间，至少排除 PID 已被同路径下的下一轮启动复用。
    if saved.is_none()
        && instance.status == ServerStatus::Running
        && let Some(ready) = instance
            .last_started_at
            .as_deref()
            .and_then(|s| s.parse::<u64>().ok())
        && process
            .started_at
            .duration_since(UNIX_EPOCH)
            .is_ok_and(|age| age > Duration::from_secs(ready.saturating_add(1)))
    {
        return Err("当前进程晚于实例已记录的开服时间，无法确认是原进程".into());
    }
    let mut session = match saved {
        Some(session) => session,
        None => ServerSession {
            started_at: process.started_at,
            capture_console: false,
            cursors: LogFileCursors::from_legacy(
                instance,
                process.started_at,
                &runtime.query_logs(None)?,
            ),
            recent_lines: Default::default(),
            recent_activity: Default::default(),
        },
    };
    session.started_at = process.started_at;
    let status = match instance.status {
        ServerStatus::Running | ServerStatus::Stopping => instance.status.clone(),
        _ => ServerStatus::Starting,
    };
    let mut processes = runtime.lock_processes()?;
    if processes
        .values()
        .any(|other| other.handle.id() == process.handle.id())
    {
        return Err("此进程已经属于其他已登记实例，请核对安装目录".into());
    }
    runtime.save_server_session(&instance.id, process.handle.id(), status, &session)?;
    processes.insert(instance.id.clone(), process);
    Ok(Recovery::Attached(session))
}
