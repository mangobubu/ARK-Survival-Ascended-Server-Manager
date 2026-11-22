use crate::{
    asa_config_metadata,
    models::{AddInstancePayload, ServerInstance},
};
use serde_json::{Map, Value, json};

pub(crate) fn config_from_payload(
    payload: &AddInstancePayload,
    instance: &ServerInstance,
) -> Value {
    let mut config = Map::new();
    asa_config_metadata::apply_static_defaults(&mut config);

    if let Some(Value::Object(imported_config)) = &payload.imported_config {
        config.extend(imported_config.clone());
    }

    config.insert("sessionName".to_string(), json!(instance.name));
    config.insert("serverPassword".to_string(), json!(payload.server_password));
    config.insert("adminPassword".to_string(), json!(payload.admin_password));
    config.insert("gamePort".to_string(), json!(payload.game_port));
    config.insert("rconEnabled".to_string(), json!(true));
    config.insert("rconPort".to_string(), json!(payload.rcon_port));
    config.insert("clusterId".to_string(), json!(instance.cluster_id));
    if let Some(directory) = &payload.cluster_dir_override {
        config.insert("clusterDirOverride".to_string(), json!(directory.trim()));
    }
    config.insert("maxPlayers".to_string(), json!(payload.max_players));
    config.insert("pve".to_string(), json!(payload.mode == "PvE"));
    config.insert("autoUpdateServer".to_string(), json!(payload.auto_install));
    Value::Object(config)
}
