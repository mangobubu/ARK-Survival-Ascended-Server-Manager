mod activity;
mod file_tail;
#[cfg(test)]
mod tests;

pub(crate) use activity::RecentActivity;
pub(crate) use file_tail::{InstanceLogReader, LogFileCursors, open_console_output};

use crate::{
    app_logs::{push_instance_status_logs, push_log_line},
    app_state::{AppRuntime, current_timestamp_text},
    models::{LogLine, LogSource, ServerLogKind, ServerStatus},
    server_log::{classify_server_log_level, should_skip_duplicate_server_log},
    server_player_events::parse_player_server_event,
    server_version::parse_asa_server_version,
};
use file_tail::{FileCursor, LogDirectory};
use regex::Regex;
use std::{
    path::Path,
    sync::{Arc, LazyLock},
    time::{Duration, SystemTime},
};

pub(crate) const SERVER_LOG_POLL_INTERVAL: Duration = Duration::from_millis(500);
const SERVER_LOG_MAX_PENDING_LINE_BYTES: usize = 8192;
const STARTUP_COMPLETE_MESSAGE: &str =
    "Server has completed startup and is now advertising for join.";
static STARTUP_LOG_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:\[[0-9 .:\-]+\]\s*)*",
        r"(?:(?:LogShooterGame|LogGameMode|LogInit|LogTemp):\s*)?(?:(?:Display|Log):\s*)?$"
    ))
    .unwrap()
});

fn confirms_startup(line: &str) -> bool {
    line.split_once(STARTUP_COMPLETE_MESSAGE)
        .is_some_and(|(prefix, _)| {
            STARTUP_LOG_PREFIX.is_match(prefix.trim_start_matches('\u{feff}').trim())
        })
}

struct LogReader<'a> {
    runtime: &'a AppRuntime,
    id: &'a str,
    started_at: SystemTime,
    source: LogDirectory,
    allow_untracked: bool,
}

#[derive(Default)]
pub(crate) struct LogBatch {
    lines: Vec<LogLine>,
    status_changed: bool,
}

impl LogBatch {
    pub(crate) fn publish(self, app: &tauri::AppHandle, runtime: &AppRuntime, id: &str) {
        for line in self.lines {
            crate::command_events::publish_sync_event_best_effort(
                app,
                crate::sync_events::LOG_LINE_EVENT,
                line,
            );
        }
        if self.status_changed {
            let _ = crate::command_events::emit_status(app, runtime, id);
        }
    }
}

impl FileCursor {
    fn read_lines(&mut self, bytes: &[u8], eof: bool) -> Vec<String> {
        let mut lines = Vec::new();
        let mut flush = |pending: &mut Vec<u8>| {
            let line = String::from_utf8_lossy(pending);
            if !line.trim().is_empty() {
                lines.push(line.trim().to_owned());
            }
            pending.clear();
        };
        for &byte in bytes {
            if byte == b'\r' || byte == b'\n' {
                flush(&mut self.pending);
            } else {
                self.pending.push(byte);
                if self.pending.len() > SERVER_LOG_MAX_PENDING_LINE_BYTES {
                    flush(&mut self.pending);
                }
            }
        }
        if eof {
            flush(&mut self.pending);
        }
        self.offset += bytes.len() as u64;
        lines
    }
}

impl LogReader<'_> {
    // 原始日志、由日志确认的状态和字节位置同一次写盘。管理器在任意一批之间退出均可续读。
    fn commit(
        &self,
        path: &Path,
        cursor: &mut FileCursor,
        bytes: &[u8],
        eof: bool,
    ) -> Result<LogBatch, String> {
        let mut next = cursor.clone();
        let lines = next.read_lines(bytes, eof);
        let mut processes = self.runtime.lock_processes()?;
        let process = match processes.get_mut(self.id) {
            Some(process) if process.started_at == self.started_at => Some(process),
            None if self.allow_untracked => None,
            _ => return Err("本轮服务端进程监控已结束".into()),
        };
        let label = self.source.label();
        let startup_ready = label.is_none()
            && lines.iter().any(|line| confirms_startup(line))
            && match process {
                Some(process) => process.try_wait().map_err(|e| e.to_string())?.is_none(),
                None => false,
            };

        let batch = self.runtime.persist_change(|data| {
            // 已取得串行写锁，提交前再按 session 校验，后续解析与写盘无需占用进程锁。
            drop(processes);
            let session = data
                .server_sessions
                .get_mut(self.id)
                .filter(|session| session.started_at == self.started_at)
                .map(Arc::make_mut)
                .ok_or_else(|| "实例运行记录已更换".to_string())?;
            let instance = data
                .instances
                .iter_mut()
                .find(|it| it.id == self.id)
                .ok_or_else(|| format!("未找到服务器实例：{}", self.id))?;
            let name = instance.name.clone();
            let mut batch = LogBatch::default();
            let became_ready = startup_ready && instance.status == ServerStatus::Starting;
            if became_ready {
                instance.status = ServerStatus::Running;
                instance.last_started_at = Some(current_timestamp_text());
                instance.last_error = None;
                batch.status_changed = true;
            }
            let mut messages = Vec::new();
            for line in lines {
                let message =
                    label.map_or_else(|| line.clone(), |label| format!("[{label}] {line}"));
                let level = classify_server_log_level(&line, self.source.level(path));
                let event = if label.is_none() {
                    if let Some(version) = parse_asa_server_version(&line)
                        && instance.server_version != version
                    {
                        instance.server_version = version;
                        batch.status_changed = true;
                    }
                    parse_player_server_event(&line)
                } else {
                    None
                };
                let is_file = self.source.kind() == ServerLogKind::File;
                let (console, file) = if event.is_none()
                    && let Some(text) = activity::activity_text(&line, self.source, path)
                {
                    session.recent_activity.observe(path, is_file, text)
                } else {
                    if should_skip_duplicate_server_log(&mut session.recent_lines, &message) {
                        continue;
                    }
                    (!is_file, is_file)
                };
                messages.push((level, message, event, console, file));
            }
            session.cursors.0.insert(path.to_owned(), next.clone());
            for (level, message, event, console, file) in messages {
                for kind in [
                    console.then_some(ServerLogKind::Console),
                    file.then_some(ServerLogKind::File),
                ]
                .into_iter()
                .flatten()
                {
                    batch.lines.push(push_log_line(
                        data,
                        LogSource::Server,
                        Some(kind),
                        &name,
                        level,
                        &message,
                    ));
                }
                if let Some(event) = event
                    && Arc::make_mut(data.online_players.entry(self.id.to_owned()).or_default())
                        .record_log(&event)
                {
                    batch.lines.extend(push_instance_status_logs(
                        data,
                        &name,
                        event.level(),
                        &event.message(),
                        None,
                    ));
                }
            }
            if became_ready {
                batch.lines.push(push_log_line(
                    data,
                    LogSource::Application,
                    None,
                    &name,
                    "success",
                    "服务端日志已确认启动完成，实例已进入运行中",
                ));
            }
            Ok(batch)
        })?;
        *cursor = next;
        Ok(batch)
    }
}
