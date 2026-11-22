use crate::{
    app_state::{AppRuntime, now_millis},
    command_events::publish_sync_event_best_effort,
    models::{JobProgress, ServerInstance},
    server_log_events::emit_server_console_log,
    steamcmd_process::read_output_lines,
    steamcmd_progress::{
        ParsedSteamCmdProgress, SteamCmdProgressTracker, TransferSnapshot,
        parse_steamcmd_progress_line, remember_tail,
    },
    sync_events::JOB_PROGRESS_EVENT,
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
        let result = read_output_lines(stream, |line| {
            remember_tail(&tail, line);
            let _ =
                emit_server_console_log(&sink.app, &sink.runtime, &sink.instance_name, level, line);
            if let Some(parsed) = parse_steamcmd_progress_line(line) {
                emit_steamcmd_transfer_progress(&sink, parsed, Some(line.to_string()), false);
            }
        })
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
