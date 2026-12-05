mod archive;
pub(crate) mod plugins;
mod release;
#[cfg(test)]
mod tests;
mod version;

pub(crate) use version::{InstalledApiVersions, is_api_log, version_from_log_line};

use crate::{
    app_state::AppRuntime,
    ark_config::server_binary_dir,
    command_events::{emit_progress_with_transfer, emit_status},
    models::ServerStatus,
    server_log_events::emit_instance_status_logs,
};
use std::{
    fs,
    future::Future,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tauri::{AppHandle, State};

const DOWNLOAD_URL: &str = "https://ark-server-api.com/resources/asa-server-api.31/download";
const CORE: &str = "ArkApi/AsaApi.dll";
const LOADER: &str = "AsaApiLoader.exe";
const RECEIPT: &str = "ArkApi/.asa-manager-release.json";
const CANCELLED: &str = "ASA Server API 部署已取消";
// 跨实例共享下载包，也避免两个记录指向同一 Win64 时交错替换文件。
static DEPLOY_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn installed_server_dir(install: &Path) -> Result<PathBuf, String> {
    let dir = server_binary_dir(install);
    if !dir.join("ArkAscendedServer.exe").is_file() {
        return Err(format!(
            "未找到 ArkAscendedServer.exe，请先通过“安装/更新”安装此实例的 ASA 服务端：{}",
            dir.display()
        ));
    }
    let root = fs::canonicalize(install).map_err(|e| format!("无法读取实例目录：{e}"))?;
    let dir = fs::canonicalize(dir).map_err(|e| format!("无法读取服务端目录：{e}"))?;
    if !dir.starts_with(&root) {
        return Err("服务端 Win64 目录位于所选实例之外".into());
    }
    Ok(dir)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ApiInstallation {
    Missing,
    Incomplete,
    ExeLoader,
    VersionDll,
}

impl ApiInstallation {
    pub(crate) fn detect(server: &Path) -> Self {
        if !server
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("ArkAscendedServer.exe"))
            || !server.is_file()
        {
            return Self::Missing;
        }
        let core = server.with_file_name(CORE).is_file();
        let loader = server.with_file_name(LOADER).is_file();
        if core && server.with_file_name("version.dll").is_file() {
            Self::VersionDll
        } else if core && loader {
            Self::ExeLoader
        } else if core || loader {
            Self::Incomplete
        } else {
            Self::Missing
        }
    }

    pub(crate) fn ready(self) -> bool {
        matches!(self, Self::ExeLoader | Self::VersionDll)
    }

    pub(crate) fn executable(self, server: &Path) -> PathBuf {
        if self == Self::ExeLoader {
            server.with_file_name(LOADER)
        } else {
            server.to_owned()
        }
    }
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err(CANCELLED.into())
    } else {
        Ok(())
    }
}

async fn cancellable<T>(
    cancel: &AtomicBool,
    work: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    let cancelled = async {
        while !cancel.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    };
    tokio::select! { biased; _ = cancelled => Err(CANCELLED.into()), result = work => result }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| format!("API 文件任务未完成：{e}"))?
}

async fn deploy(
    dir: PathBuf,
    cache: &Path,
    client: &reqwest::Client,
    url: &str,
    cancel: Arc<AtomicBool>,
    report: impl Fn(&str),
) -> Result<String, String> {
    let _guard = cancellable(&cancel, async { Ok(DEPLOY_LOCK.lock().await) }).await?;
    archive::checked_path(&dir, Path::new(CORE))?;
    let existing =
        ApiInstallation::detect(&dir.join("ArkAscendedServer.exe")) != ApiInstallation::Missing;
    report(if existing {
        "已检测到 ASA Server API，正在核对官方最新版本"
    } else {
        "正在查询 ASA Server API 官方最新版本"
    });
    let latest = cancellable(&cancel, release::latest(client, url)).await?;
    let current = if existing {
        let dir = dir.clone();
        let version = latest.version.clone();
        blocking(move || archive::already_current(&dir, &version)).await?
    } else {
        false
    };
    if current {
        return Ok(format!("ASA Server API {} 已是最新版本", latest.version));
    }

    let (package, release, cached) = cancellable(
        &cancel,
        release::get_package(client, url, latest, cache, &report),
    )
    .await?;
    report(&format!(
        "正在核对并部署 ASA Server API {}",
        release.version
    ));
    let version = release.version.clone();
    let changed = blocking(move || archive::install(&package, &dir, &version, &cancel)).await?;
    if !changed {
        return Ok(format!("ASA Server API {} 已是最新版本", release.version));
    }
    let action = if existing { "更新" } else { "部署" };
    let source = if cached {
        "共享缓存"
    } else {
        "官方下载，安装包已缓存"
    };
    Ok(format!(
        "ASA Server API {} 已{action}（{source}），下次启动实例时生效",
        release.version
    ))
}

pub(crate) async fn deploy_for_runtime(
    app: &AppHandle,
    runtime: &AppRuntime,
    id: &str,
) -> Result<String, String> {
    let (instance, operation) = runtime.begin_instance_update(id)?;
    let dir = installed_server_dir(Path::new(&instance.install_path))?;
    let client = reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(300))
        .user_agent(concat!("ASA-Server-Manager/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("无法创建 API 下载客户端：{e}"))?;
    runtime.update_instance_status(id, ServerStatus::Updating, None)?;
    let progress = |phase: &str, message: &str| {
        let _ = emit_progress_with_transfer(
            app,
            None,
            id,
            phase,
            None,
            message,
            None,
            Default::default(),
        );
    };
    progress("deployingApi", "正在检查 ASA Server API 版本");
    let _ = emit_status(app, runtime, id);
    let log = |level: &str, message: &str| {
        let _ = emit_instance_status_logs(app, runtime, &instance.name, level, message, None);
    };
    let result = deploy(
        dir,
        &runtime.api_package_cache_dir(),
        &client,
        DOWNLOAD_URL,
        operation.cancel_token(),
        |message| {
            progress("deployingApi", message);
            log("info", message);
        },
    )
    .await;
    let (phase, level, message) = match &result {
        Ok(message) => ("completed", "success", message.clone()),
        Err(error) if error == CANCELLED => ("cancelled", "warn", error.clone()),
        Err(error) => (
            "failed",
            "error",
            format!("ASA Server API 安装或更新失败：{error}"),
        ),
    };
    progress(phase, &message);
    log(level, &message);
    if result.is_err() && instance.status == ServerStatus::Error {
        runtime.update_instance_status(id, instance.status, instance.last_error)?;
    } else {
        runtime.update_instance_status(id, ServerStatus::Stopped, None)?;
    }
    let _ = emit_status(app, runtime, id);
    result
}

#[tauri::command]
pub(crate) async fn deploy_server_api(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    instance_id: String,
) -> Result<String, String> {
    deploy_for_runtime(&app, runtime.inner(), &instance_id).await
}
