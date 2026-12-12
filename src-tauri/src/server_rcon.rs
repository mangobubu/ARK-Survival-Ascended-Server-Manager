use crate::{
    app_state::AppRuntime,
    ark_config_values::number_u16,
    models::{ServerInstance, ServerStatus},
    rcon,
    rcon_history::{self, Kind},
    rcon_players::{RconPlayer, parse_list_players},
    server_log_events::{emit_instance_status_logs, emit_player_event},
    server_player_events::{PlayerServerEvent, PlayerServerEventKind},
};
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;
use tauri::AppHandle;
use tokio::time::timeout;

const PLAYER_COUNT_POLL_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InstanceMetrics {
    id: String,
    pid: Option<u32>,
    players: u32,
    memory_usage_bytes: Option<u64>,
}

// 每个管理器进程只采样一次。即使所有窗口都隐藏，仍需记录玩家进出。
pub(crate) async fn sample_instances(app: AppHandle, runtime: AppRuntime) {
    let period = Duration::from_secs(5);
    let mut timer = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        timer.tick().await;
        let Ok(instances) = runtime.list_instances() else {
            continue;
        };
        let live = instances
            .into_iter()
            .filter(|item| matches!(item.status, ServerStatus::Running | ServerStatus::Starting));
        let samples = futures_util::future::join_all(
            live.map(|item| refresh_instance_players(&app, &runtime, item)),
        )
        .await;
        let mut metrics = Vec::new();
        for sample in samples.into_iter().flatten() {
            if !matches!(
                sample.status,
                ServerStatus::Running | ServerStatus::Starting
            ) {
                continue;
            }
            #[cfg(windows)]
            let memory_usage_bytes = runtime.instance_memory_usage_bytes(
                &sample,
                &crate::ark_config::asa_server_executable(std::path::Path::new(
                    &sample.install_path,
                )),
            );
            #[cfg(not(windows))]
            let memory_usage_bytes = None;
            metrics.push(InstanceMetrics {
                id: sample.id,
                pid: sample.pid,
                players: sample.players,
                memory_usage_bytes,
            });
        }
        if !metrics.is_empty() {
            crate::command_events::publish_sync_event_best_effort(
                &app,
                crate::sync_events::INSTANCE_METRICS_EVENT,
                metrics,
            );
        }
    }
}

pub(crate) fn connection_settings<'a>(
    instance: &ServerInstance,
    config: &'a Value,
) -> Result<(u16, &'a str), String> {
    let password = config
        .get("adminPassword")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if password.is_empty() {
        return Err("管理员密码为空，无法连接 RCON".into());
    }
    Ok((number_u16(config, "rconPort", instance.rcon_port), password))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct History {
    #[serde(flatten)]
    page: rcon_history::Page,
    connected: bool,
    status: ServerStatus,
    name: String,
    rcon_port: u16,
}

pub(crate) fn history(
    runtime: &AppRuntime,
    id: &str,
    cursor: Option<&rcon_history::Cursor>,
    direction: Option<rcon_history::Direction>,
) -> Result<History, String> {
    let instance = runtime.get_instance(id)?;
    let dir = rcon_history::directory(&runtime.data_dir(), id);
    let page = match direction {
        Some(_) => rcon_history::read_page(&dir, cursor, direction),
        None => rcon_history::page(&dir, cursor),
    }
    .map_err(|e| format!("读取 RCON 历史失败：{e}"))?;
    #[cfg(windows)]
    let start = runtime.lock_processes()?.get(id).map(|p| p.started_at);
    #[cfg(windows)]
    let connected = start
        .map(|start| crate::rcon_recorder::connected(&dir, start))
        .transpose()
        .map_err(|e| format!("读取 RCON 连接状态失败：{e}"))?
        .unwrap_or(false);
    #[cfg(not(windows))]
    let connected = false;
    Ok(History {
        page,
        connected: connected && runtime.check_recovery(id).is_ok(),
        status: instance.status,
        name: instance.name,
        rcon_port: instance.rcon_port,
    })
}

pub(crate) fn clear_history(runtime: &AppRuntime, id: &str) -> Result<(), String> {
    runtime.get_instance(id)?;
    rcon_history::clear(&rcon_history::directory(&runtime.data_dir(), id))
        .map_err(|e| format!("清空 RCON 历史失败：{e}"))
}

pub(crate) async fn execute_rcon_command(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance_id: String,
    command: String,
) -> Result<String, String> {
    runtime.check_recovery(&instance_id)?;
    let instance = runtime.get_instance(&instance_id)?;
    if matches!(
        instance.status,
        ServerStatus::Stopped | ServerStatus::Queued | ServerStatus::Error
    ) {
        return Err(format!(
            "{} 当前不是运行状态，无法执行 RCON 命令",
            instance.name
        ));
    }

    let command = command.trim().trim_start_matches('/').trim().to_string();
    if command.is_empty() {
        return Err("RCON 命令不能为空".to_string());
    }
    if command.len() > 1024 {
        return Err("RCON 命令过长，请控制在 1024 个字符以内".to_string());
    }

    let config = runtime.get_config(&instance_id)?;
    let result = execute_recorded(runtime, &instance, &config, &command).await;
    let (level, message) = match &result {
        Ok(_) => ("success", format!("RCON 命令已执行：{command}")),
        Err(error) => ("warn", format!("RCON 命令：{command}：{error}")),
    };
    let _ = emit_instance_status_logs(app, runtime, &instance.name, level, &message, None);
    result
}

pub(crate) async fn execute_recorded(
    runtime: &AppRuntime,
    instance: &ServerInstance,
    config: &Value,
    command: &str,
) -> Result<String, String> {
    let dir = rcon_history::directory(&runtime.data_dir(), &instance.id);
    let record_command = rcon_history::append(&dir, Kind::Command, [command]);
    let result = match connection_settings(instance, config) {
        Ok((port, password)) => rcon::execute("127.0.0.1", port, password, command).await,
        Err(e) => Err(e),
    };
    let (kind, message) = match &result {
        Ok(response) if response.trim().is_empty() => {
            (Kind::Response, "执行完成，RCON 未返回内容。")
        }
        Ok(response) => (Kind::Response, response.as_str()),
        Err(e) => (Kind::Error, e.as_str()),
    };
    let record_response = rcon_history::append(&dir, kind, [message]);
    if let Err(e) = record_command.and(record_response) {
        return Err(match result {
            Ok(_) => format!("RCON 命令已执行，但历史记录写入失败：{e}"),
            Err(cause) => format!("{cause}；历史记录写入失败：{e}"),
        });
    }
    result
}

pub(crate) async fn refresh_instance_players(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance: ServerInstance,
) -> Result<ServerInstance, String> {
    if runtime.check_recovery(&instance.id).is_err() {
        return Ok(instance);
    }
    if matches!(instance.status, ServerStatus::Stopped | ServerStatus::Error) {
        let left_players = runtime.clear_online_players(&instance.id)?;
        emit_player_logs(
            app,
            runtime,
            &instance.name,
            left_players,
            PlayerServerEventKind::Left,
        );
        return if instance.players == 0 {
            Ok(instance)
        } else {
            runtime.update_instance_players(&instance.id, 0)
        };
    }

    if instance.status != ServerStatus::Running {
        return Ok(instance);
    }

    // 采样只需读取当前进程的连接参数，避免每五秒复制所有物品覆盖和保留的 INI。
    let Some(config) = runtime.read_state()?.configs.get(&instance.id).cloned() else {
        return Ok(instance);
    };
    let Ok((rcon_port, admin_password)) = connection_settings(&instance, &config) else {
        return Ok(instance);
    };
    match timeout(
        PLAYER_COUNT_POLL_TIMEOUT,
        rcon::execute("127.0.0.1", rcon_port, admin_password, "ListPlayers"),
    )
    .await
    {
        Ok(Ok(response)) => {
            let players = parse_list_players(&response);
            let (updated, logs) = runtime.apply_player_snapshot(&instance, players)?;
            for line in logs {
                crate::command_events::publish_sync_event_best_effort(
                    app,
                    crate::sync_events::LOG_LINE_EVENT,
                    line,
                );
            }
            Ok(updated)
        }
        Ok(Err(_)) | Err(_) => Ok(instance),
    }
}

fn emit_player_logs(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance_name: &str,
    players: Vec<RconPlayer>,
    kind: PlayerServerEventKind,
) {
    for player in players {
        let event = PlayerServerEvent { player, kind };
        let _ = emit_player_event(app, runtime, instance_name, &event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 从配置读取_rcon_端口时会校验_u16_边界() {
        assert_eq!(
            number_u16(&serde_json::json!({ "rconPort": 32330 }), "rconPort", 1),
            32330
        );
        assert_eq!(
            number_u16(&serde_json::json!({ "rconPort": 70000 }), "rconPort", 32330),
            32330
        );
        assert_eq!(number_u16(&serde_json::json!({}), "rconPort", 32330), 32330);
    }
}
