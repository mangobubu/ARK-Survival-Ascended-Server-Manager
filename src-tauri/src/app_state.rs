pub(crate) use crate::instance_runtime_config::normalize_required_rcon_config;
use crate::{
    app_logs::recover_stale_update_statuses,
    app_persistence::{
        migrate_manager_data_secrets, read_data, settings_config_contains_unprotected_secret,
        settings_config_path, write_data,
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
mod time;

use crate::asa_server_process::TrackedServerProcess;
use paths::resolve_app_data_dir;
use player_presence::InstancePlayerPresence;
pub(crate) use runtime_tasks::UpdateOperationGuard;
pub use time::{current_time_text, current_timestamp_text, now_millis};

#[derive(Clone)]
pub struct AppRuntime {
    data_dir: Arc<PathBuf>,
    api_versions: Arc<InstalledApiVersions>,
    data: Arc<Mutex<ManagerData>>,
    processes: Arc<Mutex<HashMap<String, TrackedServerProcess>>>,
    configuration_operation: Arc<Mutex<bool>>,
    lifecycle_operations: Arc<Mutex<HashSet<String>>>,
    update_cancels: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    online_players: Arc<Mutex<HashMap<String, InstancePlayerPresence>>>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerData {
    pub settings: GlobalSettings,
    pub instances: Vec<ServerInstance>,
    pub configs: HashMap<String, Value>,
    pub mods: HashMap<String, Vec<ModItem>>,
    pub logs: Vec<LogLine>,
}

impl AppRuntime {
    pub fn load(app: &AppHandle) -> Result<Self, String> {
        let data_dir = resolve_app_data_dir(app)?;
        fs::create_dir_all(&data_dir)
            .map_err(|error| format!("无法创建应用数据目录 {}：{error}", data_dir.display()))?;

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
        Ok(Self {
            data_dir: Arc::new(data_dir),
            api_versions: Arc::default(),
            data: Arc::new(Mutex::new(data)),
            processes: Arc::new(Mutex::new(HashMap::new())),
            configuration_operation: Arc::new(Mutex::new(false)),
            lifecycle_operations: Arc::new(Mutex::new(HashSet::new())),
            update_cancels: Arc::new(Mutex::new(HashMap::new())),
            online_players: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn settings(&self) -> Result<GlobalSettings, String> {
        Ok(self.lock()?.settings.clone())
    }

    pub fn data_dir(&self) -> PathBuf {
        self.data_dir.as_ref().clone()
    }

    pub fn save_settings(&self, settings: GlobalSettings) -> Result<GlobalSettings, String> {
        {
            let mut data = self.lock()?;
            data.settings = settings.clone();
        }
        self.persist()?;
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
            for bundle in bundles {
                if data
                    .instances
                    .iter()
                    .any(|item| item.id == bundle.instance.id)
                {
                    skipped += 1;
                    continue;
                }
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

    fn persist_change<T>(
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
