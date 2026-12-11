use crate::{
    app_state::{ManagerData, current_time_text, now_millis},
    models::{LogLine, LogSource, ServerLogKind, ServerStatus},
};

pub(crate) const MAX_LOG_LINES: usize = 1_500;

pub(crate) fn recover_stale_update_statuses(data: &mut ManagerData) -> bool {
    let mut recovered_instances = Vec::new();
    let mut changed = false;

    for instance in &mut data.instances {
        // 旧管理器留下的一次性跳过标记不再阻止本次按版本检查。
        changed |= std::mem::take(&mut instance.skip_auto_update_on_start_once);
        if !matches!(
            instance.status,
            ServerStatus::Updating | ServerStatus::Queued
        ) {
            continue;
        }

        instance.status = ServerStatus::Stopped;
        instance.pid = None;
        instance.players = 0;
        instance.last_error = None;
        instance.last_stopped_at = Some(current_timestamp_text());
        changed = true;
        recovered_instances.push(instance.name.clone());
    }

    for instance_name in recovered_instances {
        push_instance_status_logs(
            data,
            &instance_name,
            "warn",
            "服务端安装/更新已停止",
            Some(
                "上次安装/更新在管理器关闭前中断，已自动恢复为已停止，本次将按启动更新设置检查服务端版本。",
            ),
        );
    }

    changed
}

pub(crate) fn push_instance_status_logs(
    data: &mut ManagerData,
    instance: &str,
    level: &str,
    summary: &str,
    detail: Option<&str>,
) -> [LogLine; 2] {
    let application = push_log_line(data, LogSource::Application, None, instance, level, summary);
    let message = detail.map(|detail| format!("{summary}：{detail}"));
    let console = push_log_line(
        data,
        LogSource::Server,
        Some(ServerLogKind::Console),
        instance,
        level,
        message.as_deref().unwrap_or(summary),
    );
    [application, console]
}

pub(crate) fn push_log_line(
    data: &mut ManagerData,
    source: LogSource,
    server_log_kind: Option<ServerLogKind>,
    instance: &str,
    level: &str,
    message: &str,
) -> LogLine {
    let timestamp_id = now_millis();
    let id = data
        .logs
        .last()
        .map(|line| line.id.saturating_add(1))
        .filter(|next_id| *next_id > timestamp_id)
        .unwrap_or(timestamp_id);
    let line = LogLine {
        id,
        time: current_time_text(),
        source,
        server_log_kind,
        instance: instance.to_string(),
        level: level.to_string(),
        message: message.to_string(),
    };
    data.logs.push(line.clone());
    if data.logs.len() > MAX_LOG_LINES {
        let overflow = data.logs.len() - MAX_LOG_LINES;
        data.logs.drain(0..overflow);
    }
    line
}

fn current_timestamp_text() -> String {
    crate::app_state::current_timestamp_text()
}
