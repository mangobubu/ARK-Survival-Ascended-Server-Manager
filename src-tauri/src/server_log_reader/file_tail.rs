use super::{SERVER_LOG_POLL_INTERVAL, ServerLogLineContext, append_log_bytes};
use crate::{
    app_state::AppRuntime,
    ark_config,
    asa_server_api::is_api_log,
    models::{ServerInstance, ServerLogKind},
    server_log::SharedServerLogDeduper,
    server_version::is_server_log_candidate,
};
use std::{
    collections::HashMap,
    fs::Metadata,
    io::SeekFrom,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::AppHandle;
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    time::{MissedTickBehavior, interval},
};

const SERVER_LOG_INITIAL_BACKFILL_LIMIT: u64 = 512 * 1024;
const FILE_LOG_READ_BUFFER_BYTES: usize = 8192;

#[derive(Clone, Copy, PartialEq, Eq)]
enum LogDirectory {
    Game,
    ArkApi,
    CurseForge,
}

impl LogDirectory {
    fn label(self) -> Option<&'static str> {
        match self {
            Self::Game => None,
            Self::ArkApi => Some("ArkApi"),
            Self::CurseForge => Some("CFCore"),
        }
    }

    fn path(self, instance: &ServerInstance) -> PathBuf {
        let bin = ark_config::server_binary_dir(Path::new(&instance.install_path));
        match self {
            Self::Game => ark_config::saved_dir(instance).join("Logs"),
            Self::ArkApi => bin.join("logs"),
            Self::CurseForge => bin.join("ShooterGame/ModsUserData/logs"),
        }
    }

    fn accepts(self, path: &Path) -> bool {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        match self {
            Self::Game => {
                is_server_log_candidate(path) && !name.to_ascii_lowercase().contains("-backup-")
            }
            Self::ArkApi => is_api_log(name),
            Self::CurseForge => name.starts_with("game_83374_") && name.ends_with(".log"),
        }
    }
}

#[derive(Default)]
pub(crate) struct LogFileCursors(HashMap<PathBuf, FileCursor>);

struct FileCursor {
    created: Option<SystemTime>,
    offset: u64,
    pending: Vec<u8>,
}

impl FileCursor {
    fn new(metadata: &Metadata, offset: u64) -> Self {
        Self {
            created: metadata.created().ok(),
            offset,
            pending: Vec::new(),
        }
    }
}

impl LogFileCursors {
    pub(crate) fn before_game_start(instance: &ServerInstance) -> Self {
        // 启动前可能未能清空某个旧文件，从当时的末尾开始才是本次进程的输出。
        let mut offsets = Self::default();
        if let Ok(entries) = std::fs::read_dir(LogDirectory::Game.path(instance)) {
            for entry in entries.flatten() {
                let path = entry.path();
                if LogDirectory::Game.accepts(&path)
                    && let Ok(metadata) = entry.metadata()
                {
                    offsets
                        .0
                        .insert(path, FileCursor::new(&metadata, metadata.len()));
                }
            }
        }
        offsets
    }

    fn cursor(
        &mut self,
        path: &Path,
        metadata: &Metadata,
        source: LogDirectory,
        started_at: SystemTime,
    ) -> &mut FileCursor {
        let rotation = !self.0.is_empty();
        let cursor = self.0.entry(path.to_owned()).or_insert_with(|| {
            let offset = match source {
                LogDirectory::Game
                    if metadata
                        .modified()
                        .is_ok_and(|modified| modified < started_at) =>
                {
                    metadata.len()
                }
                LogDirectory::Game => 0,
                _ => initial_server_log_offset(metadata, started_at, rotation),
            };
            FileCursor::new(metadata, offset)
        });
        if cursor.created != metadata.created().ok() || metadata.len() < cursor.offset {
            *cursor = FileCursor::new(metadata, 0);
        }
        cursor
    }
}

pub(crate) fn attach_server_log_file_reader(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance: &ServerInstance,
    deduper: SharedServerLogDeduper,
    started_at: SystemTime,
    game_logs: LogFileCursors,
) {
    for (source, cursors) in [
        (LogDirectory::Game, game_logs),
        (LogDirectory::ArkApi, LogFileCursors::default()),
        (LogDirectory::CurseForge, LogFileCursors::default()),
    ] {
        tokio::spawn(tail_server_log_directory(
            app.clone(),
            runtime.clone(),
            instance.clone(),
            source,
            deduper.clone(),
            started_at,
            cursors,
        ));
    }
}

async fn tail_server_log_directory(
    app: AppHandle,
    runtime: AppRuntime,
    instance: ServerInstance,
    source: LogDirectory,
    deduper: SharedServerLogDeduper,
    watch_started_at: SystemTime,
    mut cursors: LogFileCursors,
) {
    let log_dir = source.path(&instance);
    let mut ticker = interval(SERVER_LOG_POLL_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let context = ServerLogLineContext {
        app: &app,
        runtime: &runtime,
        instance_id: &instance.id,
        instance_name: &instance.name,
        started_at: watch_started_at,
        deduper: &deduper,
        source_label: source.label(),
    };

    loop {
        ticker.tick().await;
        if !runtime.is_instance_process_tracked(&instance.id, watch_started_at) {
            break;
        }

        for (path, metadata) in server_log_files(&log_dir, source, watch_started_at).await {
            let cursor = cursors.cursor(&path, &metadata, source, watch_started_at);
            if metadata.len() > cursor.offset {
                let _ = read_new_server_log_bytes(&path, cursor, &context).await;
            }
        }
    }
}

async fn server_log_files(
    log_dir: &Path,
    source: LogDirectory,
    started_at: SystemTime,
) -> Vec<(PathBuf, Metadata)> {
    let mut files = Vec::new();
    let Ok(mut entries) = tokio::fs::read_dir(log_dir).await else {
        return files;
    };

    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if !source.accepts(&path) {
            continue;
        }
        let Ok(metadata) = entry.metadata().await else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        if source != LogDirectory::Game && metadata.modified().unwrap_or(UNIX_EPOCH) < started_at {
            continue;
        }
        files.push((path, metadata));
    }
    if source == LogDirectory::Game {
        return files;
    }
    files
        .into_iter()
        .max_by_key(|(_, metadata)| metadata.modified().unwrap_or(UNIX_EPOCH))
        .into_iter()
        .collect()
}

fn initial_server_log_offset(
    metadata: &std::fs::Metadata,
    watch_started_at: SystemTime,
    is_rotation: bool,
) -> u64 {
    if is_rotation {
        return 0;
    }
    if metadata.len() <= SERVER_LOG_INITIAL_BACKFILL_LIMIT {
        let threshold = watch_started_at
            .checked_sub(Duration::from_secs(2))
            .unwrap_or(watch_started_at);
        if metadata
            .modified()
            .map(|modified| modified >= threshold)
            .unwrap_or(false)
        {
            return 0;
        }
    }
    metadata.len()
}

async fn read_new_server_log_bytes(
    path: &Path,
    cursor: &mut FileCursor,
    context: &ServerLogLineContext<'_>,
) -> std::io::Result<()> {
    let mut file = tokio::fs::File::open(path).await?;
    file.seek(SeekFrom::Start(cursor.offset)).await?;

    let mut buffer = [0_u8; FILE_LOG_READ_BUFFER_BYTES];
    loop {
        let read = file.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        cursor.offset += read as u64;
        append_log_bytes(
            context,
            &mut cursor.pending,
            &buffer[..read],
            "info",
            ServerLogKind::File,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app_state::tests::test_instance, models::ServerStatus};
    use std::io::Write;

    #[tokio::test]
    async fn game_logs_skip_old_bytes_and_read_the_full_current_startup() {
        let dir = tempfile::tempdir().unwrap();
        let mut instance = test_instance("island", ServerStatus::Stopped);
        instance.install_path = dir.path().to_string_lossy().into_owned();
        let logs = LogDirectory::Game.path(&instance);
        std::fs::create_dir_all(&logs).unwrap();
        let game_log = logs.join("ShooterGame.log");
        let message = super::super::STARTUP_COMPLETE_MESSAGE;
        std::fs::write(&game_log, message).unwrap();
        let mut cursors = LogFileCursors::before_game_start(&instance);
        let started_at = SystemTime::now();
        let mut offset = |path: &Path| {
            cursors
                .cursor(
                    path,
                    &path.metadata().unwrap(),
                    LogDirectory::Game,
                    started_at,
                )
                .offset
        };
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&game_log)
            .unwrap();
        writeln!(file, "\nRCON Server listening").unwrap();
        assert_eq!(offset(&game_log), message.len() as u64);
        drop(file);
        std::fs::File::create(&game_log).unwrap();
        assert_eq!(offset(&game_log), 0);

        let new_log = logs.join("Server.log");
        let mut large = std::fs::File::create(&new_log).unwrap();
        writeln!(large, "{message}").unwrap();
        large
            .set_len(SERVER_LOG_INITIAL_BACKFILL_LIMIT + 1)
            .unwrap();
        drop(large);
        assert_eq!(offset(&new_log), 0);
        std::fs::write(logs.join("ShooterGame-backup-2026.12.05.log"), message).unwrap();
        let mut paths: Vec<_> = server_log_files(&logs, LogDirectory::Game, started_at)
            .await
            .into_iter()
            .map(|(path, _)| path)
            .collect();
        paths.sort();
        assert_eq!(paths, [new_log, game_log]);
    }

    #[tokio::test]
    async fn api_and_cfcore_filters_only_read_the_current_startup() {
        let dir = tempfile::tempdir().unwrap();
        let started = SystemTime::now() - Duration::from_secs(1);
        let old = dir.path().join("ArkApi_1_old.log");
        std::fs::File::create(&old)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000))
            .unwrap();
        let cf = dir.path().join("game_83374_2026.12.05.log");
        std::fs::write(&cf, "mod valid").unwrap();
        std::fs::write(dir.path().join("connection_log.txt"), "steam").unwrap();
        assert!(
            server_log_files(dir.path(), LogDirectory::ArkApi, started)
                .await
                .is_empty()
        );
        let api = dir.path().join("ArkApi_2_now.log");
        std::fs::write(&api, "API was successfully loaded").unwrap();
        for (source, path) in [(LogDirectory::ArkApi, api), (LogDirectory::CurseForge, cf)] {
            let files = server_log_files(dir.path(), source, started).await;
            assert_eq!(files.len(), 1);
            assert_eq!(files[0].0, path);
        }
    }

    #[test]
    fn 初次监听近期小日志会从头回放() {
        let mut file = tempfile::NamedTempFile::new().expect("创建临时日志");
        file.write_all(b"line").expect("写入临时日志");
        let metadata = file.as_file().metadata().expect("读取元数据");

        assert_eq!(
            initial_server_log_offset(&metadata, SystemTime::now(), false),
            0
        );
    }

    #[test]
    fn 初次监听旧日志会跳过已有内容() {
        let mut file = tempfile::NamedTempFile::new().expect("创建临时日志");
        file.write_all(b"line").expect("写入临时日志");
        let metadata = file.as_file().metadata().expect("读取元数据");
        let future_watch_time = SystemTime::now() + Duration::from_secs(10);

        assert_eq!(
            initial_server_log_offset(&metadata, future_watch_time, false),
            metadata.len()
        );
    }

    #[test]
    fn 轮转日志总是从头读取() {
        let mut file = tempfile::NamedTempFile::new().expect("创建临时日志");
        file.write_all(b"line").expect("写入临时日志");
        let metadata = file.as_file().metadata().expect("读取元数据");
        let future_watch_time = SystemTime::now() + Duration::from_secs(10);

        assert_eq!(
            initial_server_log_offset(&metadata, future_watch_time, true),
            0
        );
    }
}
