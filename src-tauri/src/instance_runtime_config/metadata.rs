use super::paths::{
    check_asa_install_directory, ensure_install_path_available, install_path_key,
    resolve_install_directory,
};
use super::ports::{instance_uses_port, system_port_unavailable_reason};
use super::validation::{validate_cluster_directory, validate_instance_ports};
use crate::{
    ark_config,
    instance_config_import_paths::path_text,
    models::{InstanceDetailsEdits, ServerInstance},
};
use serde_json::Value;

pub(crate) fn instance_with_config_metadata(
    instances: &[ServerInstance],
    current: &ServerInstance,
    config: &Value,
    details: &InstanceDetailsEdits,
) -> Result<ServerInstance, String> {
    let mut updated = current.clone();

    if let Some(map) = &details.map {
        let code = map.code.trim();
        if code.is_empty()
            || !code
                .chars()
                .all(|ch| ch.is_alphanumeric() || "_./-".contains(ch))
        {
            return Err("请输入单个地图关卡名或游戏资源路径".into());
        }
        updated.map_code = code.to_owned();
        updated.map = map.name.trim().to_owned();
        if updated.map.is_empty() {
            updated.map = code.to_owned();
        }
    }
    if let Some(description) = &details.description {
        updated.description = description.trim().to_owned();
    }
    if let Some(raw) = &details.install_path {
        let path = resolve_install_directory(raw)?;
        let target = path_text(&path);
        if install_path_key(&target) != install_path_key(&current.install_path) {
            ensure_install_path_available(instances, &target, Some(&current.id))?;
            check_asa_install_directory(&path)?;
            updated.install_path = target;
            updated.server_version.clear();
            updated.version_state = if ark_config::asa_server_executable(&path).is_file() {
                "已安装"
            } else {
                "未安装"
            }
            .into();
        }
    }

    if let Some(session_name) = trimmed_config_string(config, "sessionName") {
        if session_name.is_empty() {
            return Err("服务器名称不能为空".to_string());
        }
        updated.name = session_name;
    }
    if let Some(game_port) = config_u16(config, "gamePort") {
        updated.game_port = game_port;
    }
    if let Some(rcon_port) = config_u16(config, "rconPort") {
        updated.rcon_port = rcon_port;
    }
    if let Some(max_players) = config_u32(config, "maxPlayers") {
        updated.max_players = max_players;
    }
    if let Some(cluster_id) = trimmed_config_string(config, "clusterId") {
        updated.cluster_id = cluster_id;
    }
    validate_cluster_directory(
        &updated.cluster_id,
        config.get("clusterDirOverride").and_then(Value::as_str),
    )?;
    if let Some(pve) = config.get("pve").and_then(Value::as_bool) {
        updated.mode = if pve { "PvE" } else { "PvP" }.to_string();
    }

    validate_updated_instance_metadata(instances, current, &updated)?;
    Ok(updated)
}

fn validate_updated_instance_metadata(
    instances: &[ServerInstance],
    current: &ServerInstance,
    updated: &ServerInstance,
) -> Result<(), String> {
    if updated.name.trim().is_empty() {
        return Err("服务器名称不能为空".to_string());
    }
    if instances
        .iter()
        .any(|item| item.id != current.id && item.name.eq_ignore_ascii_case(updated.name.trim()))
    {
        return Err(format!("实例名称已存在：{}", updated.name.trim()));
    }
    validate_instance_ports(updated.game_port, updated.rcon_port)?;

    let other_instances: Vec<ServerInstance> = instances
        .iter()
        .filter(|item| item.id != current.id)
        .cloned()
        .collect();
    for (port, label) in [
        (updated.game_port, "游戏端口"),
        (updated.rcon_port, "RCON 端口"),
    ] {
        if instance_uses_port(&other_instances, port) {
            return Err(format!("{label} {port} 已被其他实例占用"));
        }
    }
    for (next_port, previous_port, label) in [
        (updated.game_port, current.game_port, "游戏端口"),
        (updated.rcon_port, current.rcon_port, "RCON 端口"),
    ] {
        if next_port != previous_port
            && let Some(reason) = system_port_unavailable_reason(next_port)
        {
            return Err(format!("{label} {next_port} 不可用：{reason}"));
        }
    }
    Ok(())
}

fn trimmed_config_string(config: &Value, key: &str) -> Option<String> {
    config
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .map(ToString::to_string)
}

fn config_u16(config: &Value, key: &str) -> Option<u16> {
    config
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| u16::try_from(value).ok())
}

fn config_u32(config: &Value, key: &str) -> Option<u32> {
    config
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
}
