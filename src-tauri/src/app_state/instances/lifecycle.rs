use std::path::Path;

use crate::{
    app_state::{AppRuntime, normalize_required_rcon_config, now_millis},
    ark_config,
    ark_config_values::bool_value,
    instance_config_import_paths::path_text,
    instance_runtime_config::{
        check_asa_install_directory, config_for_duplicate, config_from_payload,
        ensure_install_path_available, ensure_port_available, normalize_path_text,
        resolve_install_directory, sanitize_imported_mods, suggest_instance_ports,
        validate_instance_payload,
    },
    models::{AddInstancePayload, DuplicateInstancePayload, ModItem, ServerInstance, ServerStatus},
};
use serde_json::Value;

fn new_instance_record(id: Option<&str>) -> ServerInstance {
    ServerInstance {
        id: id
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("asa-{}", now_millis())),
        version_state: "未安装".into(),
        ..ServerInstance::default()
    }
}

impl AppRuntime {
    pub fn upsert_instance(&self, instance: ServerInstance) -> Result<ServerInstance, String> {
        self.persist_change(|data| {
            if let Some(current) = data
                .instances
                .iter_mut()
                .find(|item| item.id == instance.id)
            {
                *current = instance.clone();
            } else {
                data.instances.push(instance.clone());
            }
            Ok(instance)
        })
    }

    pub fn delete_instance(&self, instance_id: &str) -> Result<ServerInstance, String> {
        let instance = self.get_instance(instance_id)?;
        if matches!(
            instance.status,
            ServerStatus::Running
                | ServerStatus::Starting
                | ServerStatus::Stopping
                | ServerStatus::Updating
                | ServerStatus::Queued
                | ServerStatus::BackingUp
        ) {
            return Err(format!(
                "{} 正在运行任务，请先停止实例后再删除",
                instance.name
            ));
        }
        if self.is_update_running(instance_id)? {
            return Err(format!(
                "{} 正在安装/更新，请先取消任务后再删除",
                instance.name
            ));
        }
        {
            let processes = self.lock_processes()?;
            if processes.contains_key(instance_id) {
                return Err(format!(
                    "{} 的服务端进程仍在运行，请先停止实例",
                    instance.name
                ));
            }
        }

        let removed = self.persist_change(|data| {
            let index = data
                .instances
                .iter()
                .position(|item| item.id == instance_id)
                .ok_or_else(|| format!("未找到服务器实例：{instance_id}"))?;
            let removed = data.instances.remove(index);
            data.configs.remove(instance_id);
            data.pending_configs.remove(instance_id);
            data.mods.remove(instance_id);
            data.server_sessions.remove(instance_id);
            data.online_players.remove(instance_id);
            Ok(removed)
        })?;
        self.invalidate_server_version(Path::new(&removed.install_path));
        Ok(removed)
    }

    pub fn create_instance(&self, payload: AddInstancePayload) -> Result<ServerInstance, String> {
        self.create_from_payload(payload, false)
    }

    pub(crate) fn adopt_profile_instance(
        &self,
        payload: AddInstancePayload,
    ) -> Result<ServerInstance, String> {
        self.create_from_payload(payload, true)
    }

    fn create_from_payload(
        &self,
        payload: AddInstancePayload,
        adopt_existing: bool,
    ) -> Result<ServerInstance, String> {
        let _configuration = self.begin_configuration_operation()?;
        validate_instance_payload(&payload)?;

        let install_path = normalize_path_text(&payload.install_path);
        if adopt_existing && !install_path.is_dir() {
            return Err("实例目录已移动，请重新预览".into());
        }
        let instance = ServerInstance {
            name: payload.name.trim().to_string(),
            map: payload.map.trim().to_string(),
            map_code: payload.map_code.trim().to_string(),
            mode: payload.mode.clone(),
            game_port: payload.game_port,
            max_players: payload.max_players,
            install_path: install_path.to_string_lossy().into_owned(),
            rcon_port: payload.rcon_port,
            cluster_id: payload.cluster_id.trim().to_string(),
            description: payload.description.trim().to_string(),
            ..new_instance_record(payload.id.as_deref())
        };

        let config = config_from_payload(&payload, &instance);
        self.register_instance(instance, config, sanitize_imported_mods(&payload), None)
    }

    pub fn duplicate_instance(
        &self,
        source_id: &str,
        payload: DuplicateInstancePayload,
    ) -> Result<(ServerInstance, bool), String> {
        let _configuration = self.begin_configuration_operation()?;
        let (map, map_code) = payload.map.normalized()?;
        let install_path = resolve_install_directory(&payload.install_path)?;
        check_asa_install_directory(&install_path)?;

        let (source_dir, bundle, ports) = {
            let data = self.read_state()?;
            let source = data
                .instances
                .iter()
                .find(|item| item.id == source_id)
                .ok_or_else(|| format!("未找到源实例：{source_id}"))?;
            if !data.configs.contains_key(source_id) {
                return Err("请先保存源实例配置".into());
            }
            (
                ark_config::config_dir(source),
                data.saved_bundle(source)?,
                suggest_instance_ports(&data.instances),
            )
        };
        let crate::models::InstanceConfigBundle {
            instance: source,
            config,
            mods,
        } = bundle;
        let auto_install = bool_value(&config, "autoUpdateServer", true);
        let instance = ServerInstance {
            name: payload.name.trim().into(),
            map: map.into(),
            map_code: map_code.into(),
            install_path: path_text(&install_path),
            game_port: ports
                .game_port
                .ok_or("没有可按步长 10 递增的可用游戏端口")?,
            rcon_port: ports
                .rcon_port
                .ok_or("没有可按步长 10 递增的可用 RCON 端口")?,
            mode: source.mode,
            max_players: source.max_players,
            cluster_id: source.cluster_id,
            description: source.description,
            ..new_instance_record(None)
        };
        let config = config_for_duplicate(config, &instance)?;
        let created = self.register_instance(instance, config, mods, Some(&source_dir))?;
        Ok((created, auto_install))
    }

    fn register_instance(
        &self,
        instance: ServerInstance,
        config: Value,
        mods: Vec<ModItem>,
        source_dir: Option<&Path>,
    ) -> Result<ServerInstance, String> {
        let id = &instance.id;
        {
            let data = self.read_state()?;
            ensure_install_path_available(
                &data.instances,
                &instance.install_path,
                None,
                source_dir.is_some(),
            )?;
            if data.instances.iter().any(|item| item.id == *id) {
                return Err(format!("实例 ID 已存在：{id}"));
            }
            if instance.name.is_empty() {
                return Err("实例名称不能为空".into());
            }
            if data
                .instances
                .iter()
                .any(|item| item.name.eq_ignore_ascii_case(&instance.name))
            {
                return Err(format!("实例名称已存在：{}", instance.name));
            }
            ensure_port_available(&data.instances, instance.game_port, "游戏端口")?;
            ensure_port_available(&data.instances, instance.rcon_port, "RCON 端口")?;
        }
        let config = normalize_required_rcon_config(config)?;
        let applied = match source_dir {
            Some(dir) => ark_config::apply_from_directory(&instance, &config, &mods, None, dir)?,
            None => ark_config::apply_instance_config(&instance, &config, &mods)?,
        };
        if let Err(error) = self.persist_change(|data| {
            data.configs.insert(id.clone(), applied.config.into());
            data.mods.insert(id.clone(), mods.into());
            data.instances.push(instance.clone());
            Ok(())
        }) {
            return Err(applied.backups.restore(error));
        }
        Ok(instance)
    }
}
