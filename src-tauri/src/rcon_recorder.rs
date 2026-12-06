use crate::{
    app_state::AppRuntime,
    ark_config,
    asa_server_process::TrackedServerProcess,
    models::ServerStatus,
    rcon::Connection,
    rcon_history::{self, Kind},
    server_log_reader::InstanceLogReader,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, TryLockError},
    io::{self, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::sleep;

#[cfg(test)]
mod tests;

pub(crate) const ARGUMENT: &str = "--rcon-recorder";
pub(crate) const RETRY_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Serialize, Deserialize)]
struct Recorder {
    directory: PathBuf,
    server: PathBuf,
    pid: u32,
    started_at: SystemTime,
    port: u16,
    password: String,
    startup_logs: Option<InstanceLogReader>,
}

fn lock_path(dir: &Path, start: SystemTime, name: &str) -> PathBuf {
    let ticks = start
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    dir.join(format!("{ticks}-{name}.lock"))
}

fn open_lock(path: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

fn locked(path: &Path) -> io::Result<bool> {
    let file = match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    match file.try_lock_shared() {
        Ok(()) => Ok(false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

pub(crate) fn connected(dir: &Path, start: SystemTime) -> io::Result<bool> {
    locked(&lock_path(dir, start, "connected"))
}

pub(crate) fn ensure(runtime: &AppRuntime, id: &str, start: SystemTime) -> Result<(), String> {
    let data_dir = runtime.data_dir();
    let dir = rcon_history::directory(&data_dir, id);
    if locked(&lock_path(&dir, start, "worker")).map_err(|e| e.to_string())? {
        return Ok(());
    }
    // 先取文件断点、再取状态，避免在就绪行已提交后仍拿着行尾断点等待同一行。
    let session = runtime
        .server_session(id)?
        .filter(|s| s.started_at == start)
        .ok_or("本轮实例采集已结束")?;
    let instance = runtime.get_instance(id)?;
    let config = runtime.get_config(id)?;
    let (port, password) = crate::server_rcon::connection_settings(&instance, &config)?;
    let recorder = Recorder {
        directory: dir,
        server: ark_config::server_executable(&instance).ok_or("找不到实例的服务端程序")?,
        pid: instance.pid.ok_or("实例缺少 PID")?,
        started_at: start,
        port,
        password: password.into(),
        startup_logs: (instance.status == ServerStatus::Starting)
            .then(|| InstanceLogReader::new(runtime, &instance, session)),
    };
    let image = worker_image(&data_dir).map_err(|e| format!("准备 RCON 采集程序失败：{e}"))?;
    spawn_worker(Command::new(image).arg(ARGUMENT), &recorder)
}

fn spawn_worker(command: &mut Command, recorder: &Recorder) -> Result<(), String> {
    fs::create_dir_all(&recorder.directory).map_err(|e| format!("创建 RCON 历史目录失败：{e}"))?;
    let mut child = command
        .current_dir(&recorder.directory)
        .creation_flags(crate::steamcmd_process::CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("启动 RCON 采集进程失败：{e}"))?;
    // 仅向新子进程的匿名管道传递本次启动的凭据。关闭管道后采集完全独立于 GUI。
    let mut pipe = child
        .stdin
        .take()
        .ok_or("无法打开 RCON 采集进程的输入管道")?;
    serde_json::to_writer(&mut pipe, recorder).map_err(|e| e.to_string())?;
    pipe.flush().map_err(|e| e.to_string())
}

// Windows 会锁定运行中的 EXE。使用当前构建的独立副本，让管理器退出后仍能升级。
fn worker_image(data_dir: &Path) -> io::Result<PathBuf> {
    static IMAGE: Mutex<Option<PathBuf>> = Mutex::new(None);
    let cache = data_dir.join("cache").join("rcon-recorder");
    let mut image = IMAGE
        .lock()
        .map_err(|_| io::Error::other("采集程序缓存锁已损坏"))?;
    if let Some(path) = image.as_ref()
        && path.parent() == Some(cache.as_path())
        && path.is_file()
    {
        return Ok(path.clone());
    }
    fs::create_dir_all(&cache)?;
    for entry in fs::read_dir(&cache)?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("rcon-recorder-") && name.ends_with(".exe") {
            // 仍在运行的旧版由 Windows 持有，待下次启动时清理。
            let _ = fs::remove_file(entry.path());
        }
    }
    let mut temp = tempfile::Builder::new()
        .prefix("rcon-recorder-")
        .suffix(".exe")
        .tempfile_in(cache)?;
    io::copy(
        &mut File::open(std::env::current_exe()?)?,
        temp.as_file_mut(),
    )?;
    let (_, path) = temp.keep().map_err(|e| e.error)?;
    *image = Some(path.clone());
    Ok(path)
}

pub(crate) fn run() -> Result<(), String> {
    let recorder: Recorder =
        serde_json::from_reader(io::stdin().lock()).map_err(|e| e.to_string())?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(recorder.run())
}

impl Recorder {
    async fn run(mut self) -> Result<(), String> {
        let Some(mut process) =
            TrackedServerProcess::recover(self.pid, &self.server, Some(self.started_at))?
        else {
            return Ok(());
        };
        fs::create_dir_all(&self.directory).map_err(|e| e.to_string())?;
        let worker_path = lock_path(&self.directory, self.started_at, "worker");
        let lease = open_lock(&worker_path).map_err(|e| e.to_string())?;
        match lease.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(()),
            Err(TryLockError::Error(e)) => return Err(e.to_string()),
        }
        let connected_path = lock_path(&self.directory, self.started_at, "connected");
        let mut startup_logs = self.startup_logs.take();
        let collect = async {
            if let Some(logs) = &mut startup_logs {
                logs.wait_for_startup().await;
            }
            self.collect(&connected_path).await;
        };
        let ended = async {
            while process.try_wait().map_err(|e| e.to_string())?.is_none() {
                sleep(Duration::from_millis(250)).await;
            }
            Ok::<_, String>(())
        };
        tokio::select! {
            biased;
            result = ended => result?,
            _ = collect => {}
        }
        let result = rcon_history::append(
            &self.directory,
            Kind::System,
            ["实例已停止，RCON 采集结束。"],
        );
        drop(lease);
        let _ = fs::remove_file(connected_path);
        let _ = fs::remove_file(worker_path);
        result.map_err(|e| e.to_string())
    }

    async fn collect(&self, connected_path: &Path) {
        let mut last_error = String::new();
        loop {
            let result = match Connection::connect("127.0.0.1", self.port, &self.password).await {
                Ok(client) => {
                    last_error.clear();
                    self.poll_game_log(client, connected_path).await
                }
                Err(error) => Err(error),
            };
            if let Err(error) = result
                && last_error != error
            {
                let message = format!("{error}，将自动重连。");
                self.record(Kind::Error, [message.as_str()]).await;
                last_error = error;
            }
            sleep(RETRY_INTERVAL).await;
        }
    }

    async fn poll_game_log(
        &self,
        mut client: Connection,
        connected_path: &Path,
    ) -> Result<(), String> {
        let connected = open_lock(connected_path).map_err(|e| e.to_string())?;
        connected.lock().map_err(|e| e.to_string())?;
        let message = format!("RCON 已连接 127.0.0.1:{}，开始采集游戏日志。", self.port);
        self.record(Kind::Success, [message.as_str()]).await;
        loop {
            let response = client.command("GetGameLog").await?;
            let lines = response
                .lines()
                .map(str::trim)
                .filter(|line| !empty_game_line(line));
            let batch_full = lines.clone().count() >= 100;
            self.record(Kind::Game, lines).await;
            if !batch_full {
                sleep(Duration::from_secs(2)).await;
            }
        }
    }

    async fn record<'a>(&self, kind: Kind, messages: impl IntoIterator<Item = &'a str> + Clone) {
        // 收到的缓冲区可能已被 ASA 消费。磁盘短暂不可用时保留本批，恢复后再继续取日志。
        while rcon_history::append(&self.directory, kind, messages.clone()).is_err() {
            sleep(RETRY_INTERVAL).await;
        }
    }
}

fn empty_game_line(line: &str) -> bool {
    line.is_empty()
        || [
            "Keep Alive",
            "Server received, But no response!!",
            "No Game Log",
        ]
        .iter()
        .any(|empty| line.eq_ignore_ascii_case(empty))
}
