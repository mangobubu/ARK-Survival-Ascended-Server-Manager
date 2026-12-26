mod package;
#[cfg(test)]
mod tests;

use crate::{
    command_events::publish_sync_event_best_effort, sync_events::MANAGER_UPDATE_PROGRESS_EVENT,
};
use package::Installer;
use semver::Version;
use serde::Serialize;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};
use tokio::sync::Mutex;

const RELEASES: &str = "https://github.com/mangobubu/ARK-Survival-Ascended-Server-Manager/releases";
const MAX_BYTES: u64 = 256 * 1024 * 1024;
const CHECK_CACHE: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Update {
    tag: String,
    total_bytes: u64,
    #[serde(skip)]
    sha256: String,
    #[serde(skip)]
    installer_name: String,
    #[serde(skip)]
    installer_sha256: String,
}

fn archive_name(tag: &str) -> String {
    format!("asa-server-manager-{tag}-windows-x64.zip")
}

fn archive_url(tag: &str) -> String {
    format!("{RELEASES}/download/{tag}/{}", archive_name(tag))
}

fn newer_version(url: &str, current: &Version) -> Result<Option<Version>, String> {
    let version = url
        .strip_prefix(RELEASES)
        .and_then(|path| path.strip_prefix("/tag/v"))
        .and_then(|tag| Version::parse(tag).ok())
        .filter(|v| v.pre.is_empty() && v.build.is_empty())
        .ok_or("无法识别仓库的最新正式版本")?;
    Ok((version > *current).then_some(version))
}

fn checksum(sums: &str, name: &str) -> Result<String, String> {
    sums.lines()
        .filter_map(|line| line.split_once("  "))
        .find_map(|(hash, file)| (file == name).then_some(hash))
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| format!("发布清单缺少 {name} 的有效 SHA-256 校验值"))
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("ASA-Server-Manager/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("创建更新客户端失败：{e}"))
}

async fn latest(current: &Version, product: &str) -> Result<Option<Update>, String> {
    // 公开 Release 入口只查询正式版，不消耗 GitHub REST API 的匿名请求配额。
    let client = client()?;
    let release = client
        .head(format!("{RELEASES}/latest"))
        .header(reqwest::header::CACHE_CONTROL, "no-cache")
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("查询管理器版本失败：{e}"))?;
    let Some(version) = newer_version(release.url().as_str(), current)? else {
        return Ok(None);
    };
    let tag = format!("v{version}");
    let (archive, manifest) = tokio::try_join!(
        client.head(archive_url(&tag)).send(),
        client
            .get(format!("{RELEASES}/download/{tag}/SHA256SUMS.txt"))
            .send(),
    )
    .map_err(|e| format!("查询更新包失败：{}", e.without_url()))?;
    let total_bytes = archive
        .error_for_status()
        .map_err(|e| e.without_url().to_string())?
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|h| h.to_str().ok()?.parse::<u64>().ok())
        .filter(|size| (1..=MAX_BYTES).contains(size))
        .ok_or("更新包大小异常")?;
    let sums = manifest
        .error_for_status()
        .map_err(|e| e.without_url().to_string())?
        .text()
        .await
        .map_err(|e| format!("读取发布清单失败：{}", e.without_url()))?;
    let installer_name = format!("{product}_{version}_x64-setup.exe");
    Ok(Some(Update {
        sha256: checksum(&sums, &archive_name(&tag))?,
        installer_sha256: checksum(&sums, &installer_name)?,
        installer_name,
        tag,
        total_bytes,
    }))
}

// 桌面和 Web 共用一次检查与一个安装包。客户端只能确认版本，不能指定下载地址或执行路径。
#[derive(Default)]
pub(crate) struct ManagerUpdater(Mutex<UpdateState>);

#[derive(Default)]
struct UpdateState {
    checked_at: Option<Instant>,
    update: Option<Update>,
    installer: Option<Arc<Installer>>,
}

impl UpdateState {
    fn needs_check(&self, refresh: bool) -> bool {
        refresh || self.checked_at.is_none_or(|t| t.elapsed() >= CHECK_CACHE)
    }

    fn require_version(&self, tag: &str) -> Result<&Update, String> {
        self.update
            .as_ref()
            .filter(|u| u.tag == tag)
            .ok_or_else(|| "可用版本已变化，请重新检查更新".into())
    }
}

#[tauri::command]
pub(crate) async fn check_manager_update(
    app: AppHandle,
    refresh: bool,
) -> Result<Option<Update>, String> {
    let updater = app.state::<ManagerUpdater>();
    let mut state = updater.0.lock().await;
    if state.needs_check(refresh) {
        let info = app.package_info();
        let update = latest(&info.version, &info.name).await?;
        if state.update != update {
            state.installer = None;
            state.update = update;
        }
        state.checked_at = Some(Instant::now());
    }
    Ok(state.update.clone())
}

#[tauri::command]
pub(crate) async fn download_manager_update(app: AppHandle, tag: String) -> Result<(), String> {
    let updater = app.state::<ManagerUpdater>();
    let mut state = updater.0.lock().await;
    let update = state.require_version(&tag)?;
    if state.installer.is_none() {
        let installer = package::download(update, |progress| {
            publish_sync_event_best_effort(&app, MANAGER_UPDATE_PROGRESS_EVENT, progress);
        })
        .await?;
        state.installer = Some(Arc::new(installer));
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn open_manager_update(app: AppHandle, tag: String) -> Result<(), String> {
    let updater = app.state::<ManagerUpdater>();
    let mut state = updater.0.lock().await;
    state.require_version(&tag)?;
    let installer = state.installer.clone().ok_or("请先下载管理器更新包")?;
    let result = tokio::task::spawn_blocking(move || installer.open())
        .await
        .map_err(|e| format!("启动安装程序任务异常：{e}"))?;
    if result.is_err() {
        state.installer = None;
    }
    result
}
