use crate::{
    app_state::{AppRuntime, ManagerData, normalize_required_rcon_config},
    instance_runtime_config::instance_with_config_metadata,
    models::{InstanceDetailsEdits, ModItem, ServerInstance},
};
use serde_json::{Value, json};

impl AppRuntime {
    pub fn get_config(&self, instance_id: &str) -> Result<Value, String> {
        let data = self.lock()?;
        Ok(data
            .configs
            .get(instance_id)
            .cloned()
            .unwrap_or_else(|| json!({})))
    }

    pub fn get_mods(&self, instance_id: &str) -> Result<Vec<ModItem>, String> {
        let data = self.lock()?;
        Ok(data.mods.get(instance_id).cloned().unwrap_or_default())
    }

    pub fn save_config_and_mods(
        &self,
        instance_id: &str,
        config: Value,
        mods: Vec<ModItem>,
        details: &InstanceDetailsEdits,
    ) -> Result<ServerInstance, String> {
        let config = normalize_required_rcon_config(config)?;
        self.persist_change(|data| {
            let (index, updated) =
                validated_instance_metadata(data, instance_id, &config, details)?;
            data.instances[index] = updated.clone();
            data.configs.insert(instance_id.to_owned(), config);
            data.mods.insert(instance_id.to_owned(), mods);
            Ok(updated)
        })
    }

    pub(crate) fn validate_config_metadata(
        &self,
        instance_id: &str,
        config: &Value,
        details: &InstanceDetailsEdits,
    ) -> Result<ServerInstance, String> {
        let data = self.lock()?;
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
