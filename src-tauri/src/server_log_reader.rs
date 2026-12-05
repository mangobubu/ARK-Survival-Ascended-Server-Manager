mod file_tail;
#[cfg(test)]
mod tests;

pub(crate) use file_tail::{LogFileCursors, attach_server_log_file_reader};

use crate::{
    app_state::{AppRuntime, current_timestamp_text},
    command_events::{emit_instance_log, emit_status, publish_sync_event_best_effort},
    models::{ServerInstance, ServerLogKind, ServerStatus},
    server_log::{
        SharedServerLogDeduper, classify_server_log_level, should_skip_duplicate_server_log,
    },
    server_log_events::{emit_player_event, emit_server_log},
    server_player_events::parse_player_server_event,
    server_version::parse_asa_server_version,
    sync_events::INSTANCE_STATUS_EVENT,
};
use regex::Regex;
use std::{
    borrow::Cow,
    sync::LazyLock,
    time::{Duration, SystemTime},
};
use tauri::AppHandle;
use tokio::io::{AsyncRead, AsyncReadExt};

pub(crate) const SERVER_LOG_POLL_INTERVAL: Duration = Duration::from_millis(500);
const SERVER_LOG_MAX_PENDING_LINE_BYTES: usize = 8192;
const PROCESS_LOG_READ_BUFFER_BYTES: usize = 4096;
const STARTUP_COMPLETE_MESSAGE: &str =
    "Server has completed startup and is now advertising for join.";
static STARTUP_LOG_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:\[[0-9 .:\-]+\]\s*)*",
        r"(?:(?:LogShooterGame|LogGameMode|LogInit|LogTemp):\s*)?(?:(?:Display|Log):\s*)?$"
    ))
    .unwrap()
});

struct ServerLogLineContext<'a> {
    app: &'a AppHandle,
    runtime: &'a AppRuntime,
    instance_id: &'a str,
    instance_name: &'a str,
    started_at: SystemTime,
    deduper: &'a SharedServerLogDeduper,
    source_label: Option<&'static str>,
}

pub(crate) fn attach_process_log_reader<R>(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance: &ServerInstance,
    stream: Option<R>,
    level: &'static str,
    deduper: SharedServerLogDeduper,
    started_at: SystemTime,
) where
    R: AsyncRead + Unpin + Send + 'static,
{
    let Some(stream) = stream else {
        return;
    };
    let app = app.clone();
    let runtime = runtime.clone();
    let instance_id = instance.id.clone();
    let instance_name = instance.name.clone();
    tokio::spawn(async move {
        let mut stream = stream;
        let mut buffer = [0_u8; PROCESS_LOG_READ_BUFFER_BYTES];
        let mut pending = Vec::new();
        let context = ServerLogLineContext {
            app: &app,
            runtime: &runtime,
            instance_id: &instance_id,
            instance_name: &instance_name,
            started_at,
            deduper: &deduper,
            source_label: None,
        };

        loop {
            let read = match stream.read(&mut buffer).await {
                Ok(0) => break,
                Ok(read) => read,
                Err(_) => break,
            };

            append_log_bytes(
                &context,
                &mut pending,
                &buffer[..read],
                level,
                ServerLogKind::Console,
            );
        }

        if !pending.is_empty() {
            flush_pending_line(&context, &mut pending, level, ServerLogKind::Console);
        }
    });
}

fn append_log_bytes(
    context: &ServerLogLineContext<'_>,
    pending: &mut Vec<u8>,
    bytes: &[u8],
    fallback_level: &'static str,
    server_log_kind: ServerLogKind,
) {
    for byte in bytes {
        if *byte == b'\r' || *byte == b'\n' {
            flush_pending_line(context, pending, fallback_level, server_log_kind.clone());
        } else {
            pending.push(*byte);
            if pending.len() > SERVER_LOG_MAX_PENDING_LINE_BYTES {
                flush_pending_line(context, pending, fallback_level, server_log_kind.clone());
            }
        }
    }
}

fn flush_pending_line(
    context: &ServerLogLineContext<'_>,
    pending: &mut Vec<u8>,
    fallback_level: &'static str,
    server_log_kind: ServerLogKind,
) {
    let line = String::from_utf8_lossy(pending);
    handle_server_log_line(context, fallback_level, server_log_kind, &line);
    pending.clear();
}

fn handle_server_log_line(
    context: &ServerLogLineContext<'_>,
    fallback_level: &'static str,
    server_log_kind: ServerLogKind,
    line: &str,
) {
    let line = line.trim();
    if line.is_empty() {
        return;
    }
    let message = match context.source_label {
        Some(label) => Cow::Owned(format!("[{label}] {line}")),
        None => Cow::Borrowed(line),
    };
    if should_skip_duplicate_server_log(context.deduper, &message) {
        return;
    }
    let level = classify_server_log_level(line, fallback_level);
    let _ = emit_server_log(
        context.app,
        context.runtime,
        context.instance_name,
        level,
        &message,
        server_log_kind,
    );
    if context.source_label.is_some() {
        return;
    }
    match confirm_startup_from_log(
        context.runtime,
        context.instance_id,
        context.started_at,
        line,
    ) {
        Ok(true) => {
            let _ = emit_status(context.app, context.runtime, context.instance_id);
            let _ = emit_instance_log(
                context.app,
                context.runtime,
                context.instance_name,
                "success",
                "服务端日志已确认启动完成，实例已进入运行中",
            );
        }
        Ok(false) => {}
        Err(error) => {
            let _ = emit_instance_log(
                context.app,
                context.runtime,
                context.instance_name,
                "error",
                &format!("确认服务端启动状态失败：{error}"),
            );
        }
    }
    if let Some(server_version) = parse_asa_server_version(line)
        && let Ok(updated) = context
            .runtime
            .update_instance_server_version(context.instance_id, server_version)
    {
        publish_sync_event_best_effort(
            context.app,
            INSTANCE_STATUS_EVENT,
            context.runtime.with_instance_details(updated),
        );
    }
    if let Some(player_event) = parse_player_server_event(line) {
        let should_emit = context
            .runtime
            .record_player_log_event(context.instance_id, &player_event)
            .unwrap_or(true);
        if !should_emit {
            return;
        }
        let _ = emit_player_event(
            context.app,
            context.runtime,
            context.instance_name,
            &player_event,
        );
    }
}

fn confirm_startup_from_log(
    runtime: &AppRuntime,
    instance_id: &str,
    started_at: SystemTime,
    line: &str,
) -> Result<bool, String> {
    let Some((prefix, _)) = line.split_once(STARTUP_COMPLETE_MESSAGE) else {
        return Ok(false);
    };
    if !STARTUP_LOG_PREFIX.is_match(prefix.trim_start_matches('\u{feff}').trim()) {
        return Ok(false);
    }
    runtime.update_starting_instance(instance_id, started_at, |instance| {
        instance.status = ServerStatus::Running;
        instance.last_started_at = Some(current_timestamp_text());
        instance.last_error = None;
    })
}
