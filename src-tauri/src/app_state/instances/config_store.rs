use crate::{
    app_state::{AppRuntime, ManagerData, normalize_required_rcon_config},
    instance_runtime_config::instance_with_config_metadata,
    models::{
        InstanceConfigBundle, InstanceConfigDraft, InstanceDetailsEdits, ModItem, ServerInstance,
    },
};
use serde_json::{Value, json};

impl ManagerData {
    // 导出与复制读取已保存的编辑内容。正在运行的进程继续使用原来的实例资料。
    pub(crate) fn saved_bundle(
        &self,
        instance: &ServerInstance,
    ) -> Result<InstanceConfigBundle, String> {
        let id = &instance.id;
        if let Some(draft) = self.pending_configs.get(id) {
            return Ok(InstanceConfigBundle {
                instance: instance_with_config_metadata(
                    &self.instances,
                    instance,
                    &draft.config,
                    &draft.details,
                )?,
                config: draft.config.clone(),
                mods: draft.mods.clone(),
            });
        }
        Ok(InstanceConfigBundle {
            instance: instance.clone(),
            config: self
                .configs
                .get(id)
                .map(|v| v.as_ref().clone())
                .unwrap_or_else(|| json!({})),
            mods: self
                .mods
                .get(id)
                .map(|v| v.as_ref().clone())
                .unwrap_or_default(),
        })
    }
}

impl AppRuntime {
    pub(crate) fn pending_config(&self, id: &str) -> Result<Option<InstanceConfigDraft>, String> {
        Ok(self
            .read_state()?
            .pending_configs
            .get(id)
            .map(|v| v.as_ref().clone()))
    }

    pub(crate) fn defer_config(&self, id: &str, draft: InstanceConfigDraft) -> Result<(), String> {
        self.persist_change(|data| {
            validated_instance_metadata(data, id, &draft.config, &draft.details)?;
            data.pending_configs.insert(id.into(), draft.into());
            Ok(())
        })
    }

    pub fn get_config(&self, instance_id: &str) -> Result<Value, String> {
        let data = self.read_state()?;
        Ok(data
            .configs
            .get(instance_id)
            .map(|v| v.as_ref().clone())
            .unwrap_or_else(|| json!({})))
    }

    pub fn get_mods(&self, instance_id: &str) -> Result<Vec<ModItem>, String> {
        let data = self.read_state()?;
        Ok(data
            .mods
            .get(instance_id)
            .map(|v| v.as_ref().clone())
            .unwrap_or_default())
    }

    pub fn save_config_and_mods(
        &self,
        instance_id: &str,
        config: Value,
        mods: Vec<ModItem>,
        details: &InstanceDetailsEdits,
    ) -> Result<ServerInstance, String> {
        let config = normalize_required_rcon_config(config)?;
        let (updated, old_path) = self.persist_change(|data| {
            let (index, updated) =
                validated_instance_metadata(data, instance_id, &config, details)?;
            let previous = std::mem::replace(&mut data.instances[index], updated.clone());
            data.pending_configs.remove(instance_id);
            data.configs.insert(instance_id.to_owned(), config.into());
            data.mods.insert(instance_id.to_owned(), mods.into());
            Ok((updated, previous.install_path))
        })?;
        if updated.install_path != old_path {
            self.invalidate_server_version(std::path::Path::new(&old_path));
        }
        Ok(updated)
    }

    pub(crate) fn validate_config_metadata(
        &self,
        instance_id: &str,
        config: &Value,
        details: &InstanceDetailsEdits,
    ) -> Result<ServerInstance, String> {
        let data = self.read_state()?;
        validated_instance_metadata(&data, instance_id, config, details)
            .map(|(_, instance)| instance)
    }
}

fn validated_instance_metadata(
    data: &ManagerData,
    instance_id: &str,
    config: &Value,
    details: &InstanceDetailsEdits,
) -> Result<(usize, ServerInstance), String> {
    let instance_index = data
        .instances
        .iter()
        .position(|item| item.id == instance_id)
        .ok_or_else(|| format!("未找到服务器实例：{instance_id}"))?;
    let current = &data.instances[instance_index];
    let updated = instance_with_config_metadata(&data.instances, current, config, details)?;
    Ok((instance_index, updated))
}
