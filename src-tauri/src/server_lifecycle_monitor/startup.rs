use crate::{
    app_state::{AppRuntime, ServerSession},
    command_events::{emit_instance_log, emit_status},
    models::{ServerInstance, ServerStatus},
    server_lifecycle::start_instance_task,
    server_log_reader::{InstanceLogReader, SERVER_LOG_POLL_INTERVAL},
};
use std::time::{Duration, SystemTime};
use tauri::AppHandle;
use tokio::time::{MissedTickBehavior, interval};

use super::{
    apply_exited_instance_status, should_auto_restart_after_exit, take_exited_instance_process,
};

const SERVER_STARTUP_TIMEOUT: Duration = Duration::from_secs(15 * 60);

pub(crate) fn supervise_instance(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance: &ServerInstance,
    session: ServerSession,
) {
    let started_at = session.started_at;
    let logs = InstanceLogReader::new(runtime, instance, session);
    #[cfg(windows)]
    if let Err(error) = crate::rcon_recorder::ensure(runtime, &instance.id, started_at) {
        let _ = emit_instance_log(
            app,
            runtime,
            &instance.name,
            "warn",
            &format!("启动 RCON 采集失败，将自动重试：{error}"),
        );
    }
    let (app, runtime, id) = (app.clone(), runtime.clone(), instance.id.clone());
    tauri::async_runtime::spawn(async move {
        if let Err(error) = monitor(&app, &runtime, &id, started_at, logs).await {
            let _ = emit_instance_log(
                &app,
                &runtime,
                &id,
                "error",
                &format!("监控服务端失败：{error}"),
            );
        }
    });
}

async fn monitor(
    app: &AppHandle,
    runtime: &AppRuntime,
    id: &str,
    started_at: SystemTime,
    mut logs: InstanceLogReader,
) -> Result<(), String> {
    let mut ticker = interval(SERVER_LOG_POLL_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut timeout_reported = false;
    #[cfg(windows)]
    let mut recorder_check = std::time::Instant::now();
    loop {
        ticker.tick().await;
        let ended = {
            let mut processes = runtime.lock_processes()?;
            let Some(process) = processes.get_mut(id).filter(|p| p.started_at == started_at) else {
                return Ok(());
            };
            process
                .poll_supervised()
                .map_err(|e| format!("检查进程状态失败：{e}"))?
                .is_some()
        };
        logs.poll(runtime, id, ended, |batch| batch.publish(app, runtime, id))
            .await;
        let instance = runtime.get_instance(id)?;
        if ended {
            // 停止、重启的调用方负责自己的最终状态。其他在途操作结束后再消费退出码。
            let Ok(_op) = runtime.begin_lifecycle_operation(id) else {
                continue;
            };
            let Some((exit, _)) = take_exited_instance_process(runtime, id, Some(started_at))?
            else {
                return Ok(());
            };
            let restart = should_auto_restart_after_exit(runtime, id, &exit);
            apply_exited_instance_status(app, runtime, id, exit, started_at)?;
            if restart {
                emit_instance_log(
                    app,
                    runtime,
                    &instance.name,
                    "warn",
                    "已根据全局设置和实例配置触发崩溃后自动重启",
                )?;
                start_instance_task(app.clone(), runtime.clone(), id.to_owned()).await?;
            }
            return Ok(());
        }
        #[cfg(windows)]
        if recorder_check.elapsed() >= crate::rcon_recorder::RETRY_INTERVAL {
            recorder_check = std::time::Instant::now();
            let _ = crate::rcon_recorder::ensure(runtime, id, started_at);
        }
        if instance.status == ServerStatus::Starting
            && !timeout_reported
            && started_at.elapsed().unwrap_or_default() >= SERVER_STARTUP_TIMEOUT
        {
            timeout_reported = true;
            let message = "启动已超过 15 分钟，仍在等待服务端输出启动完成日志";
            if instance.last_error.as_deref() != Some(message)
                && runtime.update_starting_instance(id, started_at, |i| {
                    i.last_error = Some(message.into())
                })?
            {
                emit_instance_log(app, runtime, &instance.name, "warn", message)?;
                emit_status(app, runtime, id)?;
            }
        }
    }
}
