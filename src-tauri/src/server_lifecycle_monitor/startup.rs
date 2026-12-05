use std::time::{Duration, Instant, SystemTime};

use crate::{
    app_state::AppRuntime,
    command_events::{emit_instance_log, emit_status},
    models::ServerStatus,
};
use tauri::AppHandle;
use tokio::time::{MissedTickBehavior, interval};

use super::process_exit::{apply_exited_instance_status, take_exited_instance_process};

const PROCESS_CHECK_INTERVAL: Duration = Duration::from_secs(3);
const SERVER_STARTUP_TIMEOUT: Duration = Duration::from_secs(15 * 60);

pub(crate) async fn monitor_starting_process(
    app: AppHandle,
    runtime: AppRuntime,
    instance_id: String,
    started_at: SystemTime,
) {
    let mut ticker = interval(PROCESS_CHECK_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let monitoring_since = Instant::now();
    let mut timeout_reported = false;

    loop {
        ticker.tick().await;

        let instance = match runtime.get_instance(&instance_id) {
            Ok(instance) => instance,
            Err(_) => break,
        };
        if instance.status != ServerStatus::Starting
            || !runtime.is_instance_process_tracked(&instance_id, started_at)
        {
            break;
        }

        match take_exited_instance_process(&runtime, &instance_id, Some(started_at)) {
            Ok(Some((exit_status, process_started_at))) => {
                let _ = apply_exited_instance_status(
                    &app,
                    &runtime,
                    &instance_id,
                    exit_status,
                    process_started_at,
                );
                break;
            }
            Ok(None) => {}
            Err(error) => {
                let _ = emit_instance_log(
                    &app,
                    &runtime,
                    &instance.name,
                    "error",
                    &format!("检查启动进程状态失败：{error}"),
                );
                break;
            }
        }

        if !timeout_reported && monitoring_since.elapsed() >= SERVER_STARTUP_TIMEOUT {
            timeout_reported = true;
            let message = format!(
                "启动已超过 {} 分钟，仍在等待服务端输出启动完成日志",
                SERVER_STARTUP_TIMEOUT.as_secs() / 60
            );
            if let Ok(true) =
                runtime.update_starting_instance(&instance_id, started_at, |instance| {
                    instance.last_error = Some(message.clone());
                })
            {
                let _ = emit_instance_log(&app, &runtime, &instance.name, "warn", &message);
                let _ = emit_status(&app, &runtime, &instance_id);
            }
        }
    }
}
