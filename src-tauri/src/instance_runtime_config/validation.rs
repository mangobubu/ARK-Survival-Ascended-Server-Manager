use crate::{ark_config_values::discard_legacy_config_fields, models::AddInstancePayload};
use serde_json::{Value, json};

pub(crate) fn validate_instance_payload(payload: &AddInstancePayload) -> Result<(), String> {
    if payload.name.trim().is_empty() {
        return Err("实例名称不能为空".to_string());
    }
    if payload.map_code.trim().is_empty() {
        return Err("地图代码不能为空".to_string());
    }
    if payload.install_path.trim().is_empty() {
        return Err("实例目录不能为空".to_string());
    }
    if payload.admin_password.trim().is_empty() {
        return Err("管理员密码不能为空".to_string());
    }
    validate_cluster_directory(&payload.cluster_id, payload.cluster_dir_override.as_deref())?;
    validate_instance_ports(payload.game_port, payload.rcon_port)
}

pub(super) fn validate_cluster_directory(
    cluster_id: &str,
    directory: Option<&str>,
) -> Result<(), String> {
    if !cluster_id.trim().is_empty() && directory.is_some_and(|path| path.trim().is_empty()) {
        return Err("请为集群指定共享目录".to_string());
    }
    Ok(())
}

pub(super) fn validate_instance_ports(game_port: u16, rcon_port: u16) -> Result<(), String> {
    if game_port < 1024 || rcon_port < 1024 {
        return Err("端口必须在 1024-65535 范围内".to_string());
    }
    if game_port == rcon_port {
        return Err("游戏端口和 RCON 端口不能重复".to_string());
    }
    Ok(())
}

pub(crate) fn normalize_required_rcon_config(mut config: Value) -> Result<Value, String> {
    discard_legacy_config_fields(&mut config);
    let Some(config_map) = config.as_object_mut() else {
        return Err("实例配置格式无效".to_string());
    };
    let admin_password = config_map
        .get("adminPassword")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if admin_password.trim().is_empty() {
        return Err("管理员密码不能为空，RCON 必须启用并设置密码".to_string());
    }
    if let Some(name) = config_map
        .get("altSaveDirectoryName")
        .and_then(Value::as_str)
        && !name.trim().is_empty()
        && !crate::ark_config_values::is_directory_name(name.trim())
    {
        return Err("自定义存档目录名必须是单个文件夹名".into());
    }
    config_map.insert("rconEnabled".to_string(), json!(true));
    Ok(config)
}
