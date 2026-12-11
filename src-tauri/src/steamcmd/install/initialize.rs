use crate::steamcmd_process::{OutputLines, read_output_lines};
use std::{
    future::Future,
    io,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::{
    fs::File,
    io::AsyncRead,
    process::Command,
    time::{MissedTickBehavior, interval, timeout},
};

#[cfg(all(test, windows))]
mod tests;

pub(in crate::steamcmd) async fn initialize_steamcmd(
    directory: &Path,
    on_line: impl Fn(&str),
    cancel: Option<&AtomicBool>,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        let mut command =
            crate::steamcmd_process::steamcmd_command(&directory.join("steamcmd.exe"), directory);
        command.arg("+quit");
        run_initialization(command, directory, on_line, cancel).await
    }

    #[cfg(not(windows))]
    {
        let _ = (directory, on_line, cancel);
        Err("SteamCMD 静默安装目前仅支持 Windows".to_string())
    }
}

#[derive(Default)]
struct InitializationOutput {
    loaded_api: bool,
    unloaded_api: bool,
    last_line: Option<String>,
}

async fn read_initialization_output(
    stream: impl AsyncRead + Unpin,
    on_line: &impl Fn(&str),
) -> io::Result<InitializationOutput> {
    let mut output = InitializationOutput::default();
    read_output_lines(stream, |line| {
        output.loaded_api |= line.contains("Loading Steam API...OK");
        output.unloaded_api |= line.contains("Unloading Steam API...OK");
        output.last_line = Some(line.chars().take(500).collect());
        on_line(line);
    })
    .await?;
    Ok(output)
}

// 首次自更新可能先把进度写入安装临时目录的 bootstrap_log.txt，再刷新控制台输出。
async fn follow_bootstrap_log<T>(
    directory: &Path,
    process_output: impl Future<Output = T>,
    on_line: &impl Fn(&str),
    cancel: Option<&AtomicBool>,
) -> Result<T, String> {
    let path = directory.join("logs").join("bootstrap_log.txt");
    let mut file = None;
    let mut lines = OutputLines::default();
    let mut tick = interval(Duration::from_millis(250));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    tokio::pin!(process_output);
    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
            return Err(crate::steamcmd_update_runner::UPDATE_CANCELLED_MESSAGE.into());
        }
        let finished = tokio::select! {
            result = &mut process_output => Some(result),
            _ = tick.tick() => None,
        };
        if file.is_none() {
            file = File::open(&path).await.ok();
        }
        if let Some(file) = &mut file {
            let _ = lines.read_available(file, on_line).await;
        }
        if let Some(result) = finished {
            lines.flush(on_line);
            return Ok(result);
        }
    }
}

async fn run_initialization(
    mut command: Command,
    directory: &Path,
    on_line: impl Fn(&str),
    cancel: Option<&AtomicBool>,
) -> Result<(), String> {
    let mut child = command
        .spawn()
        .map_err(|error| format!("无法启动 SteamCMD 初始化：{error}"))?;
    let stdout = child.stdout.take().ok_or("无法读取 SteamCMD 标准输出")?;
    let stderr = child.stderr.take().ok_or("无法读取 SteamCMD 错误输出")?;
    let collect = async {
        tokio::try_join!(
            child.wait(),
            read_initialization_output(stdout, &on_line),
            read_initialization_output(stderr, &on_line),
        )
    };
    let (status, stdout, stderr) = match timeout(
        Duration::from_secs(600),
        follow_bootstrap_log(directory, collect, &on_line, cancel),
    )
    .await
    .unwrap_or_else(|_| Err("SteamCMD 首次初始化超时（10 分钟）".into()))
    {
        Ok(result) => result.map_err(|error| format!("读取 SteamCMD 初始化结果失败：{error}"))?,
        Err(error) => {
            if let Some(pid) = child.id() {
                let _ = crate::steamcmd_process::kill_process_tree(pid).await;
            }
            let _ = child.kill().await;
            return Err(error);
        }
    };

    let initialization_verified = directory.join("steamcmd.exe").is_file()
        && directory.join("steamclient.dll").is_file()
        && (stdout.loaded_api || stderr.loaded_api)
        && (stdout.unloaded_api || stderr.unloaded_api);
    if !status.success() && !initialization_verified {
        return Err(match stderr.last_line.or(stdout.last_line) {
            Some(detail) => format!("SteamCMD 初始化失败（{status}）：{detail}"),
            None => format!("SteamCMD 初始化失败，退出代码：{status}"),
        });
    }
    Ok(())
}
