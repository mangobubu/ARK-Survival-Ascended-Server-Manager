use super::{MAX_BYTES, Update, archive_url, client};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek},
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use tokio::io::AsyncWriteExt;
use zip::ZipArchive;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Progress<'a> {
    tag: &'a str,
    downloaded_bytes: u64,
    total_bytes: u64,
    bytes_per_second: u64,
}

pub(super) async fn download(
    update: &Update,
    progress: impl Fn(Progress<'_>),
) -> Result<Installer, String> {
    let response = client()?
        .get(archive_url(&update.tag))
        .timeout(Duration::from_secs(900))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("下载管理器更新包失败：{}", e.without_url()))?;
    let file = receive(response, update, progress).await?;
    let update = update.clone();
    tokio::task::spawn_blocking(move || Installer::prepare(file, &update))
        .await
        .map_err(|e| format!("处理更新包任务异常：{e}"))?
}

pub(super) async fn receive(
    mut response: reqwest::Response,
    update: &Update,
    progress: impl Fn(Progress<'_>),
) -> Result<File, String> {
    let total = update.total_bytes;
    if response.content_length().is_some_and(|len| len != total) {
        return Err("更新包大小与发布信息不符".into());
    }
    let temp = tempfile::tempfile().map_err(|e| format!("创建临时下载文件失败：{e}"))?;
    let mut file = tokio::fs::File::from_std(temp);
    let mut downloaded = 0;
    let mut sampled = 0;
    let mut timer = tokio::time::interval(Duration::from_millis(500));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    timer.reset();
    let mut last = Instant::now();
    let report = |downloaded_bytes, bytes_per_second| {
        progress(Progress {
            tag: &update.tag,
            downloaded_bytes,
            total_bytes: total,
            bytes_per_second,
        })
    };
    report(0, 0);
    loop {
        // 网络停顿时也要将速度更新为零。
        tokio::select! {
            _ = timer.tick() => {
                let speed = ((downloaded - sampled) as f64 / last.elapsed().as_secs_f64()).round();
                report(downloaded, speed as u64);
                sampled = downloaded;
                last = Instant::now();
            }
            chunk = response.chunk() => {
                let Some(chunk) = chunk.map_err(|e| format!("更新包下载中断：{}", e.without_url()))? else {
                    break;
                };
                downloaded += chunk.len() as u64;
                if downloaded > total {
                    return Err("下载内容超出更新包大小".into());
                }
                file.write_all(&chunk).await.map_err(|e| format!("写入更新包失败：{e}"))?;
            }
        }
    }
    if downloaded != total {
        return Err("更新包下载不完整".into());
    }
    file.flush()
        .await
        .map_err(|e| format!("保存更新包失败：{e}"))?;
    report(downloaded, 0);
    Ok(file.into_std().await)
}

pub(super) struct Installer {
    directory: TempDir,
    size: u64,
    sha256: String,
}

fn verify_file(file: &mut File, size: u64, sha256: &str, label: &str) -> Result<(), String> {
    let mut hash = Sha256::new();
    let bytes = io::copy(&mut file.take(size + 1), &mut hash)
        .map_err(|e| format!("读取{label}失败：{e}"))?;
    if bytes != size || format!("{:x}", hash.finalize()) != sha256 {
        return Err(format!("{label}大小或 SHA-256 校验失败，请重新下载"));
    }
    Ok(())
}

impl Installer {
    pub(super) fn prepare(mut file: File, update: &Update) -> Result<Self, String> {
        file.rewind().map_err(|e| e.to_string())?;
        verify_file(&mut file, update.total_bytes, &update.sha256, "更新包")?;

        // 发布 ZIP 同时含有便携版主程序。只读取本版本的 NSIS 安装程序，不使用压缩包内的路径写盘。
        let mut zip = ZipArchive::new(file).map_err(|e| format!("更新包格式无效：{e}"))?;
        let name = &update.installer_name;
        let entry = zip
            .by_name(name)
            .map_err(|_| format!("更新包缺少安装程序 {name}"))?;
        let size = entry.size();
        if !entry.is_file() || !(1..=MAX_BYTES).contains(&size) {
            return Err("更新包中的安装程序无效".into());
        }
        let installer = Self {
            directory: tempfile::tempdir().map_err(|e| format!("创建更新目录失败：{e}"))?,
            sha256: update.installer_sha256.clone(),
            size,
        };
        let mut output =
            File::create_new(installer.path()).map_err(|e| format!("创建安装程序失败：{e}"))?;
        let written = io::copy(&mut entry.take(size + 1), &mut output)
            .map_err(|e| format!("解压安装程序失败：{e}"))?;
        if written != size {
            return Err("安装程序解压不完整".into());
        }
        drop(output);
        installer.verified_file()?;
        Ok(installer)
    }

    pub(super) fn path(&self) -> PathBuf {
        self.directory.path().join("setup.exe")
    }

    pub(super) fn verified_file(&self) -> Result<File, String> {
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ);
        }
        let mut file = options
            .open(self.path())
            .map_err(|e| format!("读取安装程序失败：{e}"))?;
        verify_file(&mut file, self.size, &self.sha256, "安装程序")?;
        Ok(file)
    }

    pub(super) fn open(&self) -> Result<(), String> {
        // 在校验和启动期间禁止其他进程写入或替换安装程序。
        let _guard = self.verified_file()?;
        Command::new(self.path())
            .current_dir(self.directory.path())
            .spawn()
            .map_err(|e| format!("无法打开更新安装程序：{e}"))?;
        Ok(())
    }
}
