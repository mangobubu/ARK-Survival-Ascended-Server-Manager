use crate::{
    app_state::{AppRuntime, now_millis},
    command_events::publish_sync_event_best_effort,
    models::{JobProgress, ServerInstance},
    server_log_events::emit_server_console_log,
    steamcmd_process::OutputLines,
    steamcmd_progress::{
        ParsedSteamCmdProgress, SteamCmdProgressTracker, TransferSnapshot,
        parse_steamcmd_progress_line, remember_tail,
    },
    sync_events::{JOB_PROGRESS_EVENT, LOG_LINE_EVENT},
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{AppHandle, ipc::Channel};
use tokio::{io::AsyncRead, task::JoinHandle, time::timeout};

#[derive(Clone)]
pub(crate) struct SteamCmdProgressSink {
    app: AppHandle,
    runtime: AppRuntime,
    channel: Channel<JobProgress>,
    instance_id: String,
    instance_name: String,
    tracker: Arc<Mutex<SteamCmdProgressTracker>>,
}

impl SteamCmdProgressSink {
    pub(crate) fn new(
        app: &AppHandle,
        runtime: &AppRuntime,
        channel: &Channel<JobProgress>,
        instance: &ServerInstance,
    ) -> Self {
        Self {
            app: app.clone(),
            runtime: runtime.clone(),
            channel: channel.clone(),
            instance_id: instance.id.clone(),
            instance_name: instance.name.clone(),
            tracker: Arc::new(Mutex::new(SteamCmdProgressTracker::default())),
        }
    }
}

pub(crate) fn emit_steamcmd_transfer_progress(
    sink: &SteamCmdProgressSink,
    parsed: ParsedSteamCmdProgress,
    detail: Option<String>,
    from_manifest: bool,
) {
    let now = Instant::now();
    let (snapshot, should_emit, progress_log) = match sink.tracker.lock() {
        Ok(mut tracker) => tracker.update(
            parsed.downloaded_bytes,
            parsed.total_bytes,
            parsed.percent,
            &parsed.phase,
            &parsed.message,
            now,
            from_manifest,
        ),
        Err(_) => return,
    };

    if from_manifest && let Some(message) = progress_log {
        let _ = emit_server_console_log(
            &sink.app,
            &sink.runtime,
            &sink.instance_name,
            "info",
            &message,
        );
    }

    if should_emit {
        let payload = JobProgress {
            job_id: format!("job-{}", now_millis()),
            instance_id: Some(sink.instance_id.clone()),
            phase: parsed.phase,
            percent: snapshot.percent,
            message: parsed.message,
            detail,
            downloaded_bytes: snapshot.downloaded_bytes,
            total_bytes: snapshot.total_bytes,
            bytes_per_second: snapshot.bytes_per_second,
        };
        let _ = sink.channel.send(payload.clone());
        publish_sync_event_best_effort(&sink.app, JOB_PROGRESS_EVENT, payload);
    }
}

pub(crate) fn transfer_snapshot(sink: &SteamCmdProgressSink) -> TransferSnapshot {
    sink.tracker
        .lock()
        .map(|tracker| tracker.snapshot())
        .unwrap_or_default()
}

const BATCH_LINES: usize = 64;
const BATCH_INTERVAL: Duration = Duration::from_millis(100);

struct ConsoleBatch<F: FnMut(&[String])> {
    lines: Vec<String>,
    commit: F,
}

impl<F: FnMut(&[String])> ConsoleBatch<F> {
    fn push(&mut self, line: &str) {
        self.lines.push(line.to_owned());
        if self.lines.len() == BATCH_LINES {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if !self.lines.is_empty() {
            (self.commit)(&self.lines);
            self.lines.clear();
        }
    }
}

impl<F: FnMut(&[String])> Drop for ConsoleBatch<F> {
    fn drop(&mut self) {
        // 取消更新后若管道未及时关闭，读取任务被中断时也保留已收到的完整行。
        self.flush();
    }
}

async fn read_console_batches(
    mut stream: impl AsyncRead + Unpin,
    mut on_line: impl FnMut(&str),
    commit: impl FnMut(&[String]),
) -> std::io::Result<()> {
    let mut batch = ConsoleBatch {
        lines: Vec::with_capacity(BATCH_LINES),
        commit,
    };
    let mut output = OutputLines::default();
    loop {
        // 超时只提交完整行。跨多次读取的 UTF-8 字节留在 OutputLines 中。
        let mut consume = |line: &str| {
            on_line(line);
            batch.push(line);
        };
        match timeout(
            BATCH_INTERVAL,
            output.read_available(&mut stream, &mut consume),
        )
        .await
        {
            Ok(result) => {
                output.flush(consume);
                return result;
            }
            Err(_) => batch.flush(),
        }
    }
}

pub(crate) fn spawn_command_log_reader<R>(
    sink: &SteamCmdProgressSink,
    stream: Option<R>,
    level: &'static str,
    tail: Arc<Mutex<VecDeque<String>>>,
) -> Option<JoinHandle<()>>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    let stream = stream?;
    let sink = sink.clone();
    Some(tokio::spawn(async move {
        let result = read_console_batches(
            stream,
            |line| {
                remember_tail(&tail, line);
                if let Some(parsed) = parse_steamcmd_progress_line(line) {
                    emit_steamcmd_transfer_progress(&sink, parsed, Some(line.to_string()), false);
                }
            },
            |messages| match sink
                .runtime
                .add_console_batch(&sink.instance_name, level, messages)
            {
                Ok(lines) => {
                    for line in lines {
                        publish_sync_event_best_effort(&sink.app, LOG_LINE_EVENT, line);
                    }
                }
                Err(error) => eprintln!("写入 SteamCMD 输出失败：{error}"),
            },
        )
        .await;
        if let Err(error) = result {
            let _ = emit_server_console_log(
                &sink.app,
                &sink.runtime,
                &sink.instance_name,
                "warn",
                &format!("读取 SteamCMD 输出失败：{error}"),
            );
        }
    }))
}

pub(crate) async fn wait_for_log_readers(readers: Vec<Option<JoinHandle<()>>>) {
    for mut reader in readers.into_iter().flatten() {
        if timeout(Duration::from_secs(2), &mut reader).await.is_err() {
            reader.abort();
            let _ = reader.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn 密集输出按批提交且保留末尾无换行文本() {
        let text = "进度\r\n".repeat(BATCH_LINES * 2) + "完成";
        let mut sizes = Vec::new();
        let mut tail = String::new();
        read_console_batches(
            text.as_bytes(),
            |line| tail = line.to_owned(),
            |batch| sizes.push(batch.len()),
        )
        .await
        .unwrap();
        assert_eq!(sizes, [BATCH_LINES, BATCH_LINES, 1]);
        assert_eq!(tail, "完成");
    }

    #[tokio::test]
    async fn 等待管道期间及时提交并保留跨批的中文字符() {
        let (mut writer, reader) = tokio::io::duplex(128);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(read_console_batches(
            reader,
            |_| {},
            move |batch| {
                tx.send(batch.to_vec()).unwrap();
            },
        ));
        writer.write_all(b"first\n\xe4").await.unwrap();
        let first = timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first, ["first"]);
        writer.write_all(b"\xb8\xad\n").await.unwrap();
        drop(writer);
        task.await.unwrap().unwrap();
        assert_eq!(rx.recv().await.unwrap(), ["中"]);
    }

    #[tokio::test]
    async fn 中断管道读取后仍保留已接收的完整日志() {
        let (mut writer, reader) = tokio::io::duplex(128);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (seen, mut received) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(read_console_batches(
            reader,
            move |_| {
                let _ = seen.send(());
            },
            move |batch| {
                tx.send(batch.to_vec()).unwrap();
            },
        ));
        writer.write_all(b"received\nunfinished").await.unwrap();
        timeout(Duration::from_secs(2), received.recv())
            .await
            .unwrap()
            .unwrap();
        task.abort();
        let _ = task.await;
        assert_eq!(rx.recv().await.unwrap(), ["received"]);
        assert!(rx.recv().await.is_none());
    }
}
