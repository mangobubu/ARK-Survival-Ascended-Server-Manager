use super::{
    WORKERS_DIRECTORY, depot_cache::sync_installed_manifests, install::initialize_steamcmd,
};
use crate::steamcmd_update_runner::UPDATE_CANCELLED_MESSAGE;
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

pub(crate) async fn sync_update_manifests(
    root: &Path,
    executable: &Path,
    install: &Path,
) -> Result<usize, String> {
    let worker = executable
        .parent()
        .ok_or("缺少 SteamCMD 工作目录")?
        .to_owned();
    let root = root.to_owned();
    let install = install.to_owned();
    tokio::task::spawn_blocking(move || sync_installed_manifests(&root, &worker, &install))
        .await
        .map_err(|error| format!("读取 Steam 内容清单缓存失败：{error}"))?
        .map_err(|error| format!("准备 ASA 更新所需的内容清单失败：{error}"))
}

pub(crate) async fn worker_executable(
    root: &Path,
    slot: usize,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let source = root.join("steamcmd.exe");
    if !source.is_file() {
        return Err(format!("SteamCMD 不存在：{}", source.display()));
    }
    if slot == 0 {
        return Ok(source);
    }

    // 每个并发槽位独占一个客户端。只复制启动程序，账号、库清单和服务端文件不随之复制。
    let directory = root.join(WORKERS_DIRECTORY).join((slot + 1).to_string());
    let executable = directory.join("steamcmd.exe");
    let ready = directory.join(".initialized");
    let client = directory.join("steamclient.dll");
    if ready.is_file() && executable.is_file() && client.is_file() {
        return Ok(executable);
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(UPDATE_CANCELLED_MESSAGE.into());
    }
    tokio::fs::create_dir_all(&directory)
        .await
        .map_err(|e| format!("无法创建 SteamCMD 工作目录 {}：{e}", directory.display()))?;
    if ready.exists() {
        tokio::fs::remove_file(&ready)
            .await
            .map_err(|e| format!("无法重置 SteamCMD 初始化标记：{e}"))?;
    }
    tokio::fs::copy(source, &executable)
        .await
        .map_err(|e| format!("无法准备 SteamCMD 并发工作目录：{e}"))?;
    initialize_steamcmd(&directory, |_| {}, Some(cancel)).await?;
    if !client.is_file() {
        return Err(format!("SteamCMD 初始化后未找到 {}", client.display()));
    }
    tokio::fs::write(&ready, [])
        .await
        .map_err(|e| format!("无法记录 SteamCMD 初始化结果：{e}"))?;
    Ok(executable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[tokio::test]
    async fn 顺序任务使用原安装且附加工作目录按需复用() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let source = root.join("steamcmd.exe");
        fs::write(&source, b"primary").unwrap();
        let cancel = AtomicBool::new(false);
        assert_eq!(worker_executable(root, 0, &cancel).await.unwrap(), source);
        let workers = root.join("asa-update-workers");
        assert!(!workers.exists());
        assert_eq!(
            worker_executable(root, 1, &AtomicBool::new(true))
                .await
                .unwrap_err(),
            UPDATE_CANCELLED_MESSAGE
        );
        assert!(!workers.exists());
        let second = workers.join("2");
        fs::create_dir_all(&second).unwrap();
        let worker = second.join("steamcmd.exe");
        for path in [
            &worker,
            &second.join(".initialized"),
            &second.join("steamclient.dll"),
        ] {
            fs::write(path, b"initialized").unwrap();
        }
        assert_eq!(worker_executable(root, 1, &cancel).await.unwrap(), worker);
        assert_eq!(fs::read(&worker).unwrap(), b"initialized");
    }
}
