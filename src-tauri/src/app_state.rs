pub(crate) use crate::instance_runtime_config::normalize_required_rcon_config;
use crate::{
    app_logs::recover_stale_update_statuses,
    app_persistence::{
        migrate_manager_data_secrets, read_data, settings_config_contains_unprotected_secret,
        settings_config_path, write_data, write_settings_config,
    },
    asa_server_api::InstalledApiVersions,
    models::{GlobalSettings, LogLine, ModItem, ServerInstance},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::AtomicBool},
};
use tauri::AppHandle;

mod instances;
mod logs;
mod paths;
mod player_presence;
mod runtime_tasks;
mod server_sessions;
mod time;
mod update_queue;

use crate::asa_server_process::TrackedServerProcess;
use paths::resolve_app_data_dir;
pub(crate) use player_presence::InstancePlayerPresence;
pub(crate) use runtime_tasks::UpdateOperationGuard;
pub(crate) use server_sessions::ServerSession;
pub use time::{current_time_text, current_timestamp_text, now_millis};
use update_queue::UpdateQueue;

#[derive(Clone)]
pub struct AppRuntime {
    data_dir: Arc<PathBuf>,
    #[cfg(windows)]
    _data_lock: Option<Arc<fs::File>>,
    recovery_errors: Arc<Mutex<HashMap<String, String>>>,
    api_versions: Arc<InstalledApiVersions>,
    data: Arc<Mutex<ManagerData>>,
    processes: Arc<Mutex<HashMap<String, TrackedServerProcess>>>,
    configuration_operation: Arc<Mutex<bool>>,
    lifecycle_operations: Arc<Mutex<HashSet<String>>>,
    update_cancels: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    update_queue: Arc<UpdateQueue>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerData {
    pub settings: GlobalSettings,
    pub instances: Vec<ServerInstance>,
    pub configs: HashMap<String, Value>,
    pub mods: HashMap<String, Vec<ModItem>>,
    pub logs: Vec<LogLine>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub(crate) server_sessions: HashMap<String, ServerSession>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub(crate) online_players: HashMap<String, InstancePlayerPresence>,
}

impl AppRuntime {
    pub fn load(app: &AppHandle) -> Result<Self, String> {
        Self::load_directory(resolve_app_data_dir(app)?)
    }

    pub(crate) fn load_directory(data_dir: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&data_dir)
            .map_err(|error| format!("无法创建应用数据目录 {}：{error}", data_dir.display()))?;
        #[cfg(windows)]
        let data_lock = {
            use std::os::windows::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0)
                .open(data_dir.join("manager.lock"))
                .map_err(|error| {
                    format!("无法独占管理器数据目录，若已有管理器正在运行请先退出该窗口：{error}")
                })?
        };

        let had_settings_config = settings_config_path(&data_dir).exists();
        let settings_config_needs_secret_protection =
            had_settings_config && settings_config_contains_unprotected_secret(&data_dir)?;
        let mut data = read_data(&data_dir)?;
        let migrated_secrets = migrate_manager_data_secrets(&mut data)?;
        let recovered_stale_updates = recover_stale_update_statuses(&mut data);
        if !had_settings_config
            || settings_config_needs_secret_protection
            || migrated_secrets
            || recovered_stale_updates
        {
            write_data(&data_dir, &data)?;
        }
        let update_queue = Arc::new(UpdateQueue::new(data.settings.max_concurrent_updates));
        Ok(Self {
            data_dir: Arc::new(data_dir),
            #[cfg(windows)]
            _data_lock: Some(Arc::new(data_lock)),
            recovery_errors: Arc::default(),
            api_versions: Arc::default(),
            data: Arc::new(Mutex::new(data)),
            processes: Arc::new(Mutex::new(HashMap::new())),
            configuration_operation: Arc::new(Mutex::new(false)),
            lifecycle_operations: Arc::new(Mutex::new(HashSet::new())),
            update_cancels: Arc::new(Mutex::new(HashMap::new())),
            update_queue,
        })
    }

    pub fn settings(&self) -> Result<GlobalSettings, String> {
        Ok(self.lock()?.settings.clone())
    }

    pub(crate) fn try_steam_query(&self) -> Option<update_queue::SteamQueryGuard<'_>> {
        self.update_queue.try_query()
    }

    pub fn data_dir(&self) -> PathBuf {
        self.data_dir.as_ref().clone()
    }

    pub fn save_settings(&self, settings: GlobalSettings) -> Result<GlobalSettings, String> {
        let mut data = self.lock()?;
        write_settings_config(&self.data_dir, &settings)?;
        data.settings = settings.clone();
        self.update_queue.set_limit(settings.max_concurrent_updates);
        Ok(settings)
    }

    pub fn snapshot(&self) -> Result<ManagerData, String> {
        Ok(self.lock()?.clone())
    }

    pub fn replace_from_import(
        &self,
        bundles: Vec<crate::models::InstanceConfigBundle>,
    ) -> Result<(usize, usize), String> {
        let _configuration = self.begin_configuration_operation()?;
        self.persist_change(|data| {
            let mut imported = 0;
            let mut skipped = 0;
            for mut bundle in bundles {
                if data
                    .instances
                    .iter()
                    .any(|item| item.id == bundle.instance.id)
                {
                    skipped += 1;
                    continue;
                }
                // 配置包可来自另一台主机。PID 和运行意图只能来自本机启动记录。
                bundle.instance.pid = None;
                bundle.instance.status = crate::models::ServerStatus::Stopped;
                bundle.instance.players = 0;
                bundle.instance.last_error = None;
                data.configs
                    .insert(bundle.instance.id.clone(), bundle.config);
                data.mods.insert(bundle.instance.id.clone(), bundle.mods);
                data.instances.push(bundle.instance);
                imported += 1;
            }
            Ok((imported, skipped))
        })
    }

    pub fn persist(&self) -> Result<(), String> {
        let data = self.lock()?;
        write_data(&self.data_dir, &data)
    }

    pub(crate) fn persist_change<T>(
        &self,
        change: impl FnOnce(&mut ManagerData) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut data = self.lock()?;
        let mut next = data.clone();
        let result = change(&mut next)?;
        write_data(&self.data_dir, &next)?;
        *data = next;
        Ok(result)
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, ManagerData>, String> {
        self.data
            .lock()
            .map_err(|_| "管理器状态锁已损坏".to_string())
    }
}

#[cfg(test)]
pub(crate) mod tests;
