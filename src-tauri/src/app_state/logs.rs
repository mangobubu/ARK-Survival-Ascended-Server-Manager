use super::AppRuntime;
use crate::{
    app_logs::{MAX_LOG_LINES, push_instance_status_logs, push_log_line},
    models::{LogLine, LogSource, ServerLogKind},
};
use std::{
    collections::VecDeque,
    sync::{Arc, mpsc},
};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LogCursor {
    first_id: u64,
    last_id: u64,
    count: usize,
}

#[derive(serde::Serialize)]
#[serde(untagged)]
pub(crate) enum LogUpdate {
    Snapshot(Vec<LogLine>),
    Append { append: Vec<LogLine> },
}

type StoredLogs = VecDeque<Arc<LogLine>>;
const MAX_CONSOLE_BATCHES: usize = 16;

fn copy_from(logs: &StoredLogs, start: usize) -> Vec<LogLine> {
    logs.range(start..)
        .map(|line| line.as_ref().clone())
        .collect()
}

fn log_update(logs: &StoredLogs, limit: usize, cursor: Option<LogCursor>) -> LogUpdate {
    // 只接受上次校准快照仍完整存在的游标。中途清除、截断或换页时返回新快照。
    if let Some(cursor) = cursor
        && cursor.count > 0
        && cursor.count <= limit
        && let Some(last) = logs.iter().rposition(|line| line.id == cursor.last_id)
        && let Some(first) = (last + 1).checked_sub(cursor.count)
        && logs[first].id == cursor.first_id
        && (first == 0 || cursor.count == limit)
    {
        return LogUpdate::Append {
            append: copy_from(logs, (last + 1).max(logs.len().saturating_sub(limit))),
        };
    }
    LogUpdate::Snapshot(copy_from(logs, logs.len().saturating_sub(limit)))
}

pub(super) struct ConsoleRequest {
    instance: String,
    level: String,
    messages: Vec<String>,
    reply: mpsc::Sender<Result<Vec<LogLine>, String>>,
}

fn append_console(
    data: &mut super::ManagerData,
    instance: &str,
    level: &str,
    messages: &[String],
) -> Vec<LogLine> {
    messages
        .iter()
        .map(|message| {
            push_log_line(
                data,
                LogSource::Server,
                Some(ServerLogKind::Console),
                instance,
                level,
                message,
            )
        })
        .collect()
}

impl AppRuntime {
    pub(crate) fn add_instance_status_logs(
        &self,
        instance: &str,
        level: &str,
        summary: &str,
        detail: Option<&str>,
    ) -> Result<[LogLine; 2], String> {
        self.persist_change(|data| {
            Ok(push_instance_status_logs(
                data, instance, level, summary, detail,
            ))
        })
    }

    pub fn add_log(&self, instance: &str, level: &str, message: &str) -> Result<LogLine, String> {
        self.add_log_with_source(LogSource::Application, None, instance, level, message)
    }

    pub fn add_server_log_with_kind(
        &self,
        instance: &str,
        level: &str,
        message: &str,
        server_log_kind: ServerLogKind,
    ) -> Result<LogLine, String> {
        self.add_log_with_source(
            LogSource::Server,
            Some(server_log_kind),
            instance,
            level,
            message,
        )
    }

    pub(crate) fn add_console_batch(
        &self,
        instance: &str,
        level: &str,
        messages: &[String],
    ) -> Result<Vec<LogLine>, String> {
        if messages.is_empty() {
            return Ok(Vec::new());
        }
        // 复用写锁等待时间收集其他实例的批次，不额外等待定时器。每批在落盘后才返回。
        let (reply, result) = mpsc::channel();
        let leader = {
            let mut queue = self
                .pending_console
                .lock()
                .map_err(|_| "日志队列锁已损坏")?;
            if queue.len() >= MAX_CONSOLE_BATCHES {
                drop(queue);
                return self
                    .persist_change(|data| Ok(append_console(data, instance, level, messages)));
            }
            queue.push(ConsoleRequest {
                instance: instance.into(),
                level: level.into(),
                messages: messages.to_vec(),
                reply,
            });
            queue.len() == 1
        };
        if leader {
            self.commit_console_queue()?;
        }
        result.recv().map_err(|_| "日志提交已中断".to_string())?
    }

    fn commit_console_queue(&self) -> Result<(), String> {
        let take_pending = || {
            self.pending_console
                .lock()
                .map(|mut queue| std::mem::take(&mut *queue))
                .map_err(|_| "日志队列锁已损坏".to_string())
        };
        let mut requests = Vec::new();
        let committed = self.persist_change(|data| {
            requests = take_pending()?;
            Ok(requests
                .iter()
                .map(|r| append_console(data, &r.instance, &r.level, &r.messages))
                .collect::<Vec<_>>())
        });
        match committed {
            Ok(batches) => {
                for (request, batch) in requests.into_iter().zip(batches) {
                    let _ = request.reply.send(Ok(batch));
                }
            }
            Err(error) => {
                // 获取写锁失败时闭包未执行，也要通知所有等待者。
                if requests.is_empty() {
                    requests = take_pending()?;
                }
                for request in requests {
                    let _ = request.reply.send(Err(error.clone()));
                }
            }
        }
        Ok(())
    }

    fn add_log_with_source(
        &self,
        source: LogSource,
        server_log_kind: Option<ServerLogKind>,
        instance: &str,
        level: &str,
        message: &str,
    ) -> Result<LogLine, String> {
        self.persist_change(|data| {
            Ok(push_log_line(
                data,
                source,
                server_log_kind,
                instance,
                level,
                message,
            ))
        })
    }

    pub fn query_logs(&self, limit: Option<usize>) -> Result<Vec<LogLine>, String> {
        let data = self.read_state()?;
        let limit = limit.unwrap_or(MAX_LOG_LINES);
        let start = data.logs.len().saturating_sub(limit);
        Ok(copy_from(&data.logs, start))
    }

    pub(crate) fn sync_logs(
        &self,
        limit: Option<usize>,
        cursor: Option<LogCursor>,
    ) -> Result<LogUpdate, String> {
        Ok(log_update(
            &self.read_state()?.logs,
            limit.unwrap_or(MAX_LOG_LINES),
            cursor,
        ))
    }

    pub fn clear_logs(&self) -> Result<(), String> {
        self.persist_change(|data| {
            data.logs.clear();
            Ok(())
        })
    }

    pub fn clear_logs_by_scope(
        &self,
        source: LogSource,
        instance: Option<&str>,
        server_log_kind: Option<ServerLogKind>,
    ) -> Result<(), String> {
        self.persist_change(|data| {
            data.logs.retain(|line| {
                let matches_instance = instance.is_none_or(|target| line.instance == target);
                let matches_kind = server_log_kind.as_ref().is_none_or(|target| {
                    line.server_log_kind
                        .as_ref()
                        .unwrap_or(&ServerLogKind::Console)
                        == target
                });
                !(line.source == source && matches_instance && matches_kind)
            });
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 超过合并上限的并发日志均能返回并单独恢复() {
        use std::time::{Duration, Instant};

        let dir = tempfile::tempdir().unwrap();
        let runtime = crate::app_state::tests::test_runtime(dir.path());
        let batches = MAX_CONSOLE_BATCHES + 4;
        std::thread::scope(|scope| {
            let writer = runtime.lock_writer().unwrap();
            for index in 0..batches {
                let runtime = &runtime;
                scope.spawn(move || {
                    let name = format!("实例-{index}");
                    let lines = runtime
                        .add_console_batch(&name, "info", &[name.clone(), "完成".into()])
                        .unwrap();
                    assert_eq!(lines.len(), 2);
                    assert_eq!(lines[0].message, name);
                    assert_eq!(lines[1].message, "完成");
                    assert!(lines.iter().all(|line| line.instance == name));
                });
            }
            let start = Instant::now();
            while runtime.pending_console.lock().unwrap().len() < MAX_CONSOLE_BATCHES {
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::yield_now();
            }
            assert_eq!(
                runtime.pending_console.lock().unwrap().len(),
                MAX_CONSOLE_BATCHES
            );
            drop(writer);
        });
        assert!(runtime.pending_console.lock().unwrap().is_empty());
        let restored = crate::app_persistence::read_data(dir.path()).unwrap();
        assert_eq!(restored.logs.len(), batches * 2);
        let names: std::collections::HashSet<_> =
            restored.logs.iter().map(|line| &line.instance).collect();
        assert_eq!(names.len(), batches);
    }

    #[test]
    fn 日志跨环形边界后增量读取保持顺序且过期游标回退快照() {
        let mut data = crate::app_state::ManagerData::default();
        let mut append = |i: usize| {
            push_log_line(
                &mut data,
                LogSource::Application,
                None,
                "测试",
                "info",
                &i.to_string(),
            )
        };
        let first = append(0);
        for i in 1..MAX_LOG_LINES + 4 {
            append(i);
        }
        let logs = &data.logs;
        assert_eq!(logs.len(), MAX_LOG_LINES);
        assert_eq!(logs[0].message, "4");
        let cursor = LogCursor {
            first_id: logs[MAX_LOG_LINES - 12].id,
            last_id: logs[MAX_LOG_LINES - 3].id,
            count: 10,
        };
        let LogUpdate::Append { append } = log_update(logs, 10, Some(cursor)) else {
            panic!("有效游标应增量读取");
        };
        assert_eq!(append.len(), 2);
        assert_eq!(append[0].message, (MAX_LOG_LINES + 2).to_string());
        let expired = LogCursor {
            first_id: first.id,
            last_id: first.id,
            count: 1,
        };
        assert!(
            matches!(log_update(logs, 10, Some(expired)), LogUpdate::Snapshot(rows) if rows.len() == 10)
        );
    }

    #[test]
    #[ignore = "临时目录写盘基准，耗时随磁盘和构建模式变化"]
    fn 日志批量写入耗时() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = crate::app_state::tests::test_runtime(dir.path());
        runtime
            .persist_change(|data| {
                for i in 0..10 {
                    data.instances.push(crate::app_state::tests::test_instance(
                        &i.to_string(),
                        crate::models::ServerStatus::Stopped,
                    ));
                }
                for _ in 0..500 {
                    push_log_line(
                        data,
                        LogSource::Application,
                        None,
                        "管理器",
                        "info",
                        "状态变化",
                    );
                }
                Ok(())
            })
            .unwrap();
        let started = std::time::Instant::now();
        let messages = vec!["SteamCMD 进度".to_owned(); 256];
        for batch in messages.chunks(64) {
            runtime.add_console_batch("模拟服", "info", batch).unwrap();
        }
        println!("写入 256 条日志 {:?}", started.elapsed());
        assert_eq!(
            crate::app_persistence::read_data(dir.path())
                .unwrap()
                .logs
                .len(),
            756
        );
    }

    #[test]
    fn 增量日志仅返回新行且删除中间行后重建快照() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = crate::app_state::tests::test_runtime(dir.path());
        let first = runtime.add_log("a", "info", "1").unwrap();
        runtime.add_log("b", "info", "2").unwrap();
        let last = runtime.add_log("a", "info", "3").unwrap();
        let cursor = || {
            Some(LogCursor {
                first_id: first.id,
                last_id: last.id,
                count: 3,
            })
        };
        assert!(
            matches!(runtime.sync_logs(Some(3), cursor()).unwrap(), LogUpdate::Append { append } if append.is_empty())
        );
        runtime.add_log("a", "info", "4").unwrap();
        assert!(
            matches!(runtime.sync_logs(Some(3), cursor()).unwrap(), LogUpdate::Append { append } if append.len() == 1 && append[0].message == "4")
        );
        runtime
            .clear_logs_by_scope(LogSource::Application, Some("b"), None)
            .unwrap();
        assert!(
            matches!(runtime.sync_logs(Some(3), cursor()).unwrap(), LogUpdate::Snapshot(lines) if lines.len() == 3 && lines[1].message == "3")
        );
        runtime.clear_logs().unwrap();
        assert!(
            matches!(runtime.sync_logs(Some(3), cursor()).unwrap(), LogUpdate::Snapshot(lines) if lines.is_empty())
        );
    }
}
