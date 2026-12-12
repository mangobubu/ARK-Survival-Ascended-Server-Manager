use super::{LogBatch, LogReader};
use crate::{
    app_state::{AppRuntime, ServerSession},
    ark_config,
    asa_server_api::is_api_log,
    models::{ServerInstance, ServerLogKind},
    server_version::is_server_log_candidate,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{File, Metadata},
    io::{self, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

const SERVER_LOG_INITIAL_BACKFILL_LIMIT: u64 = 512 * 1024;
const FILE_LOG_READ_BUFFER_BYTES: usize = 8192;
const CURSOR_CLEANUP_INTERVAL: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum LogDirectory {
    Game,
    ArkApi,
    CurseForge,
    Console,
}

impl LogDirectory {
    pub(super) fn label(self) -> Option<&'static str> {
        match self {
            Self::Game | Self::Console => None,
            Self::ArkApi => Some("ArkApi"),
            Self::CurseForge => Some("CFCore"),
        }
    }

    pub(super) fn kind(self) -> ServerLogKind {
        if self == Self::Console {
            ServerLogKind::Console
        } else {
            ServerLogKind::File
        }
    }

    pub(super) fn level(self, path: &Path) -> &'static str {
        if self == Self::Console && path.ends_with("stderr.log") {
            "error"
        } else {
            "info"
        }
    }

    fn path(self, instance: &ServerInstance) -> PathBuf {
        let bin = ark_config::server_binary_dir(Path::new(&instance.install_path));
        match self {
            Self::Game => ark_config::saved_dir(instance).join("Logs"),
            Self::ArkApi => bin.join("logs"),
            Self::CurseForge => bin.join("ShooterGame/ModsUserData/logs"),
            Self::Console => unreachable!("控制台文件位于管理器数据目录"),
        }
    }

    fn accepts(self, path: &Path) -> bool {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        match self {
            Self::Game => {
                is_server_log_candidate(path) && !name.to_ascii_lowercase().contains("-backup-")
            }
            Self::ArkApi => is_api_log(name),
            Self::CurseForge => name.starts_with("game_83374_") && name.ends_with(".log"),
            Self::Console => matches!(name, "stdout.log" | "stderr.log"),
        }
    }
}

fn console_directory(runtime: &AppRuntime, id: &str) -> PathBuf {
    runtime
        .data_dir()
        .join("runtime-logs")
        .join(format!("{:x}", Sha256::digest(id.as_bytes())))
}

pub(crate) fn open_console_output(runtime: &AppRuntime, id: &str) -> io::Result<(File, File)> {
    let dir = console_directory(runtime, id);
    std::fs::create_dir_all(&dir)?;
    Ok((
        File::create(dir.join("stdout.log"))?,
        File::create(dir.join("stderr.log"))?,
    ))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct LogFileCursors(pub(super) HashMap<PathBuf, FileCursor>);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct FileCursor {
    created: Option<SystemTime>,
    pub(super) offset: u64,
    pub(super) pending: Vec<u8>,
}

impl FileCursor {
    pub(super) fn new(metadata: &Metadata, offset: u64) -> Self {
        Self {
            created: metadata.created().ok(),
            offset,
            pending: Vec::new(),
        }
    }
}

const GAME_DIRECTORIES: [LogDirectory; 3] = [
    LogDirectory::Game,
    LogDirectory::ArkApi,
    LogDirectory::CurseForge,
];

impl LogFileCursors {
    // 文件可能暂时被游戏独占。仅移除明确不存在的路径，保留读取失败文件的偏移和半行。
    async fn missing_paths(&self) -> Vec<PathBuf> {
        let mut missing = Vec::new();
        for path in self.0.keys() {
            if matches!(tokio::fs::try_exists(path).await, Ok(false)) {
                missing.push(path.clone());
            }
        }
        missing
    }

    #[cfg(windows)]
    pub(crate) fn from_legacy(
        instance: &ServerInstance,
        started_at: SystemTime,
        history: &[crate::models::LogLine],
    ) -> Self {
        use crate::models::LogSource;
        use std::collections::HashSet;
        use std::io::{BufRead, BufReader};
        let known: HashSet<&str> = history
            .iter()
            .filter(|l| l.instance == instance.name && l.source == LogSource::Server)
            .map(|l| l.message.as_str())
            .collect();
        let mut cursors = Self::default();
        for source in GAME_DIRECTORIES {
            let Ok(entries) = std::fs::read_dir(source.path(instance)) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !source.accepts(&path) {
                    continue;
                }
                let Ok(metadata) = entry.metadata() else {
                    continue;
                };
                if !metadata.is_file() {
                    continue;
                }
                let mut cursor = FileCursor::new(&metadata, 0);
                if metadata.modified().is_ok_and(|t| t < started_at) {
                    cursor.offset = metadata.len();
                } else if !known.is_empty()
                    && let Ok(file) = File::open(&path)
                {
                    // 旧版仅保存文本。以文件中已收录的完整行作为首次迁移的锚点。
                    // 启动中的实例从本轮文件重读，确保升级恰逢启动完成时也能确认就绪。
                    if instance.status != crate::models::ServerStatus::Starting {
                        let mut reader = BufReader::new(std::io::Read::take(file, metadata.len()));
                        let mut buffer = Vec::new();
                        let mut pos = 0;
                        while let Ok(n) = reader.read_until(b'\n', &mut buffer) {
                            if n == 0 {
                                break;
                            }
                            pos += n as u64;
                            let text = String::from_utf8_lossy(&buffer);
                            let text = text.trim();
                            let matched = source.label().map_or_else(
                                || known.contains(text),
                                |label| known.contains(format!("[{label}] {text}").as_str()),
                            );
                            if matched && buffer.ends_with(b"\n") {
                                cursor.offset = pos;
                            }
                            buffer.clear();
                        }
                    }
                }
                cursors.0.insert(path, cursor);
            }
        }
        cursors
    }

    pub(crate) fn before_game_start(instance: &ServerInstance) -> Self {
        let mut cursors = Self::default();
        for source in GAME_DIRECTORIES {
            if let Ok(entries) = std::fs::read_dir(source.path(instance)) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if source.accepts(&path)
                        && let Ok(metadata) = entry.metadata()
                        && metadata.is_file()
                    {
                        cursors
                            .0
                            .insert(path, FileCursor::new(&metadata, metadata.len()));
                    }
                }
            }
        }
        cursors
    }

    fn cursor(
        &mut self,
        path: &Path,
        metadata: &Metadata,
        source: LogDirectory,
        started_at: SystemTime,
    ) -> &mut FileCursor {
        let rotation = self.0.keys().any(|other| other.parent() == path.parent());
        let cursor = self.0.entry(path.to_owned()).or_insert_with(|| {
            let offset = match source {
                LogDirectory::Console => 0,
                _ if metadata
                    .modified()
                    .is_ok_and(|modified| modified < started_at) =>
                {
                    metadata.len()
                }
                LogDirectory::Game => 0,
                _ if metadata
                    .created()
                    .is_ok_and(|created| created >= started_at) =>
                {
                    0
                }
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

#[derive(Serialize, Deserialize)]
pub(crate) struct InstanceLogReader {
    directories: Vec<(LogDirectory, PathBuf)>,
    cursors: LogFileCursors,
    started_at: SystemTime,
    #[serde(skip)]
    last_cleanup: Option<std::time::Instant>,
}

impl InstanceLogReader {
    pub(crate) fn new(
        runtime: &AppRuntime,
        instance: &ServerInstance,
        session: ServerSession,
    ) -> Self {
        let mut directories = Vec::new();
        if session.capture_console {
            directories.push((
                LogDirectory::Console,
                console_directory(runtime, &instance.id),
            ));
        }
        directories.extend(GAME_DIRECTORIES.map(|source| (source, source.path(instance))));
        Self {
            directories,
            cursors: session.cursors,
            started_at: session.started_at,
            last_cleanup: None,
        }
    }

    pub(crate) async fn poll(
        &mut self,
        runtime: &AppRuntime,
        id: &str,
        finished: bool,
        publish: impl FnMut(LogBatch),
    ) {
        self.poll_session(runtime, id, finished, false, publish)
            .await;
    }

    pub(crate) async fn drain(
        &mut self,
        runtime: &AppRuntime,
        id: &str,
        publish: impl FnMut(LogBatch),
    ) {
        self.poll_session(runtime, id, true, true, publish).await;
    }

    async fn poll_session(
        &mut self,
        runtime: &AppRuntime,
        id: &str,
        finished: bool,
        allow_untracked: bool,
        mut publish: impl FnMut(LogBatch),
    ) {
        let started_at = self.started_at;
        if !finished
            && self
                .last_cleanup
                .is_none_or(|last| last.elapsed() >= CURSOR_CLEANUP_INTERVAL)
        {
            self.last_cleanup = Some(std::time::Instant::now());
            let missing = self.cursors.missing_paths().await;
            if !missing.is_empty() && runtime.forget_log_cursors(id, started_at, &missing).is_ok() {
                for path in missing {
                    self.cursors.0.remove(&path);
                }
            }
        }
        self.read_changes(finished, |source, path, cursor, bytes, eof| {
            let context = LogReader {
                runtime,
                id,
                started_at,
                source,
                allow_untracked,
            };
            publish(
                context
                    .commit(path, cursor, bytes, eof)
                    .map_err(io::Error::other)?,
            );
            Ok(())
        })
        .await;
    }

    #[cfg(windows)]
    pub(crate) async fn wait_for_startup(&mut self) {
        self.directories
            .retain(|(source, _)| source.label().is_none());
        loop {
            let mut ready = false;
            self.read_changes(false, |_, _, cursor, bytes, eof| {
                ready |= cursor
                    .read_lines(bytes, eof)
                    .iter()
                    .any(|line| super::confirms_startup(line));
                Ok(())
            })
            .await;
            if ready {
                return;
            }
            tokio::time::sleep(super::SERVER_LOG_POLL_INTERVAL).await;
        }
    }

    async fn read_changes(
        &mut self,
        finished: bool,
        mut consume: impl FnMut(LogDirectory, &Path, &mut FileCursor, &[u8], bool) -> io::Result<()>,
    ) {
        for &(source, ref directory) in &self.directories {
            for (path, metadata) in server_log_files(directory, source, self.started_at).await {
                let cursor = self
                    .cursors
                    .cursor(&path, &metadata, source, self.started_at);
                if metadata.len() > cursor.offset || (finished && !cursor.pending.is_empty()) {
                    let _ = read_new_server_log_bytes(
                        &path,
                        cursor,
                        metadata.len(),
                        finished,
                        |cursor, bytes, eof| consume(source, &path, cursor, bytes, eof),
                    )
                    .await;
                }
            }
        }
    }
}

impl AppRuntime {
    fn forget_log_cursors(
        &self,
        id: &str,
        started_at: SystemTime,
        paths: &[PathBuf],
    ) -> Result<(), String> {
        self.persist_change(|data| {
            let session = data
                .server_sessions
                .get_mut(id)
                .filter(|s| s.started_at == started_at)
                .ok_or("实例运行记录已更换")?;
            let cursors = &mut std::sync::Arc::make_mut(session).cursors.0;
            for path in paths {
                cursors.remove(path);
            }
            Ok(())
        })
    }
}

async fn server_log_files(
    log_dir: &Path,
    source: LogDirectory,
    started_at: SystemTime,
) -> Vec<(PathBuf, Metadata)> {
    let Ok(mut entries) = tokio::fs::read_dir(log_dir).await else {
        return vec![];
    };
    let mut files = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        // Windows 的目录项可能仍报告写入句柄打开时的大小，实时读取以文件句柄为准。
        if source.accepts(&path)
            && let Ok(file) = tokio::fs::File::open(&path).await
            && let Ok(metadata) = file.metadata().await
            && metadata.is_file()
            && (matches!(source, LogDirectory::Game | LogDirectory::Console)
                || metadata.modified().unwrap_or(UNIX_EPOCH) >= started_at)
        {
            files.push((path, metadata));
        }
    }
    files.sort_by_key(|(_, meta)| meta.modified().unwrap_or(UNIX_EPOCH));
    files
}

fn initial_server_log_offset(metadata: &Metadata, started_at: SystemTime, rotation: bool) -> u64 {
    if rotation
        || (metadata.len() <= SERVER_LOG_INITIAL_BACKFILL_LIMIT
            && metadata.modified().is_ok_and(|modified| {
                modified
                    >= started_at
                        .checked_sub(Duration::from_secs(2))
                        .unwrap_or(started_at)
            }))
    {
        0
    } else {
        metadata.len()
    }
}

async fn read_new_server_log_bytes(
    path: &Path,
    cursor: &mut FileCursor,
    length: u64,
    finished: bool,
    mut consume: impl FnMut(&mut FileCursor, &[u8], bool) -> io::Result<()>,
) -> io::Result<()> {
    let mut file = tokio::fs::File::open(path).await?;
    file.seek(SeekFrom::Start(cursor.offset)).await?;
    let mut buffer = [0_u8; FILE_LOG_READ_BUFFER_BYTES];
    loop {
        let count = length
            .saturating_sub(cursor.offset)
            .min(buffer.len() as u64) as usize;
        let read = file.read(&mut buffer[..count]).await?;
        let eof = finished && cursor.offset + read as u64 >= length;
        if read == 0 && (!eof || cursor.pending.is_empty()) {
            break;
        }
        consume(cursor, &buffer[..read], eof)?;
        if cursor.offset >= length {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app_state::tests::test_instance, models::ServerStatus};
    use std::io::Write;

    #[tokio::test]
    async fn 日志轮转只清除已删除文件的游标并保护新会话() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = crate::app_state::tests::test_runtime(dir.path());
        let mut instance = test_instance("one", ServerStatus::Running);
        instance.install_path = dir.path().to_string_lossy().into_owned();
        runtime.upsert_instance(instance.clone()).unwrap();
        let logs = LogDirectory::Game.path(&instance);
        std::fs::create_dir_all(&logs).unwrap();
        let old = logs.join("old.log");
        let current = logs.join("current.log");
        std::fs::write(&old, "old").unwrap();
        std::fs::write(&current, "current").unwrap();
        let session = ServerSession {
            started_at: SystemTime::now(),
            capture_console: false,
            cursors: LogFileCursors::before_game_start(&instance),
            recent_lines: Default::default(),
            recent_activity: Default::default(),
        };
        let start = session.started_at;
        runtime
            .save_server_session("one", None, ServerStatus::Running, &session)
            .unwrap();
        std::fs::remove_file(&old).unwrap();
        let mut reader = InstanceLogReader::new(&runtime, &instance, session);
        reader
            .poll(&runtime, "one", false, |_| panic!("不应重放旧日志"))
            .await;
        assert_eq!(reader.cursors.0.len(), 1);
        assert!(
            runtime
                .forget_log_cursors("one", UNIX_EPOCH, std::slice::from_ref(&current))
                .is_err()
        );
        let saved = runtime.server_session("one").unwrap().unwrap();
        assert_eq!(saved.started_at, start);
        assert_eq!(saved.cursors.0.len(), 1);
        assert_eq!(saved.cursors.0[&current].offset, 7);
    }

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
        // 明确这是启动后写入的日志，避免 Windows 文件时间精度影响用例。
        large
            .set_modified(started_at + Duration::from_secs(1))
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
