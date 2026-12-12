#[cfg(test)]
mod tests;

use super::{key_values, server_appmanifest_path};
use crate::{app_state::AppRuntime, ark_config::asa_server_executable, models::ServerInstance};
use serde::Serialize;
use std::{
    collections::HashMap,
    num::NonZeroU32,
    path::Path,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

const BUILD_TTL: Duration = Duration::from_secs(300);
const RETRY_DELAY: Duration = Duration::from_secs(30);

struct CachedBuild {
    directory: String,
    result: Result<NonZeroU32, String>,
    checked: Instant,
}

static CACHE: Mutex<Option<CachedBuild>> = Mutex::const_new(None);

pub(crate) async fn public_build_id(
    runtime: &AppRuntime,
    refresh: bool,
) -> Result<NonZeroU32, String> {
    let requested = Instant::now();
    let mut cache = CACHE.lock().await;
    let directory = runtime.settings()?.steam_cmd_path;
    if let Some(entry) = cache.as_ref()
        && entry.directory == directory
        && entry.valid_for(requested, refresh)
    {
        return entry.result.clone();
    }
    let _client = runtime
        .try_steam_query()
        .ok_or("SteamCMD 正在安装或更新服务端，请稍后刷新")?;
    let result = query_steam(Path::new(&directory)).await;
    *cache = Some(CachedBuild {
        directory,
        result: result.clone(),
        checked: Instant::now(),
    });
    result
}

impl CachedBuild {
    fn valid_for(&self, requested: Instant, refresh: bool) -> bool {
        // 同时到达的启动检查、桌面和 Web 手动刷新只发起一次匿名登录。
        if requested <= self.checked {
            return true;
        }
        let ttl = if self.result.is_ok() {
            BUILD_TTL
        } else {
            RETRY_DELAY
        };
        !refresh && self.checked.elapsed() < ttl
    }

    fn matches_install(&self, installed: Option<NonZeroU32>) -> bool {
        matches!(self.result, Ok(id) if Some(id) == installed)
    }
}

#[cfg(windows)]
async fn query_steam(directory: &Path) -> Result<NonZeroU32, String> {
    use crate::{models::ASA_DEDICATED_SERVER_APP_ID, steamcmd_process::steamcmd_command};

    let exe = directory.join("steamcmd.exe");
    if !exe.is_file() {
        return Err("未找到 SteamCMD，请检查全局设置中的 SteamCMD 目录".into());
    }
    let mut command = steamcmd_command(&exe, directory);
    command.args([
        "+login",
        "anonymous",
        "+app_info_update",
        "1",
        "+app_info_print",
        ASA_DEDICATED_SERVER_APP_ID,
        "+quit",
    ]);
    // steamcmd_command 已启用 kill_on_drop，超时不会留下占用主客户端的进程。
    let output = tokio::time::timeout(Duration::from_secs(120), command.output())
        .await
        .map_err(|_| "查询 Steam 公开构建超时".to_string())?
        .map_err(|error| format!("无法调用 SteamCMD 查询公开构建：{error}"))?;
    if !output.status.success() {
        return Err(format!("SteamCMD 查询公开构建失败（{}）", output.status));
    }
    parse_query_output(&String::from_utf8_lossy(&output.stdout))
}

fn parse_query_output(text: &str) -> Result<NonZeroU32, String> {
    if !text.contains("Waiting for user info...OK") {
        return Err("SteamCMD 未能完成匿名登录".into());
    }
    key_values::public_build(text).ok_or_else(|| "Steam 未返回 ASA 公开分支的 BuildID".into())
}

#[cfg(not(windows))]
async fn query_steam(_: &Path) -> Result<NonZeroU32, String> {
    Err("查询 Steam 公开构建目前仅支持 Windows".into())
}

pub(crate) fn installed_build_id(root: &Path) -> Option<NonZeroU32> {
    let acf = std::fs::read_to_string(server_appmanifest_path(root)).ok()?;
    key_values::installed_build(&acf)
}

// 手动更新可能先于下一次定时检查拿到新构建，不能用旧缓存把它标成可更新。
pub(crate) fn invalidate_outdated_build(installed: Option<NonZeroU32>) {
    if let Ok(mut cache) = CACHE.try_lock()
        && let Some(entry) = cache.as_ref()
        && !entry.matches_install(installed)
    {
        *cache = None;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum BuildState {
    NotInstalled,
    Unverified,
    Unavailable,
    Current,
    UpdateAvailable,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstanceBuild {
    install_path: String,
    build_id: Option<NonZeroU32>,
    pub(crate) state: BuildState,
}

pub(crate) fn check_instance(
    instance: &ServerInstance,
    public: Option<NonZeroU32>,
) -> InstanceBuild {
    let root = Path::new(&instance.install_path);
    let installed = asa_server_executable(root).is_file();
    let build_id = installed.then(|| installed_build_id(root)).flatten();
    let state = match (installed, build_id, public) {
        (false, _, _) => BuildState::NotInstalled,
        (_, _, None) => BuildState::Unavailable,
        (_, None, _) => BuildState::Unverified,
        (_, Some(local), Some(target)) if local == target => BuildState::Current,
        _ => BuildState::UpdateAvailable,
    };
    InstanceBuild {
        install_path: instance.install_path.clone(),
        build_id,
        state,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BuildReport {
    public_build_id: Option<NonZeroU32>,
    error: Option<String>,
    instances: HashMap<String, InstanceBuild>,
}

pub(crate) async fn build_report(
    runtime: &AppRuntime,
    refresh: bool,
) -> Result<BuildReport, String> {
    let result = public_build_id(runtime, refresh).await;
    let public = result.as_ref().ok().copied();
    let instances = runtime
        .list_instances()?
        .into_iter()
        .map(|instance| {
            let build = check_instance(&instance, public);
            (instance.id, build)
        })
        .collect();
    Ok(BuildReport {
        public_build_id: public,
        error: result.err(),
        instances,
    })
}

#[tauri::command]
pub(crate) async fn get_steam_build_status(
    runtime: tauri::State<'_, AppRuntime>,
    refresh: bool,
) -> Result<BuildReport, String> {
    build_report(runtime.inner(), refresh).await
}
