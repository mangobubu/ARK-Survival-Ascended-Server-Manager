use crate::{
    ark_config_values::launch_arg_tokens,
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

pub(crate) fn config_for_duplicate(
    mut source: Value,
    instance: &ServerInstance,
) -> Result<Value, String> {
    let fields = source.as_object_mut().ok_or("源实例配置格式无效")?;
    fields.insert("sessionName".into(), json!(instance.name));
    fields.insert("gamePort".into(), json!(instance.game_port));
    fields.insert("rconPort".into(), json!(instance.rcon_port));
    if let Some(args) = fields.get("customLaunchArgs").and_then(Value::as_str)
        && let Some(filtered) = without_custom_port_args(args)
    {
        fields.insert("customLaunchArgs".into(), json!(filtered));
    }
    Ok(source)
}

// 旧实例的额外启动参数可能再次指定端口。保留其余参数的原文与引号。
fn without_custom_port_args(args: &str) -> Option<String> {
    let is_port = |option: &str| {
        option.split_once('=').is_some_and(|(key, _)| {
            key.eq_ignore_ascii_case("port") || key.eq_ignore_ascii_case("rconport")
        })
    };
    let mut changed = false;
    let mut kept = Vec::new();
    for (raw, arg) in launch_arg_tokens(args) {
        let port_flag = arg.strip_prefix('-').is_some_and(is_port);
        if !port_flag && !arg.starts_with('?') {
            kept.push(raw.to_owned());
            continue;
        }
        let quoted = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"'));
        let mut options = String::new();
        // 旧配置可以把多个 ?选项连写在同一参数中。
        changed |= port_flag;
        for option in quoted.unwrap_or(raw).split('?').skip(1) {
            if is_port(option) {
                changed = true;
            } else {
                options.push('?');
                options.push_str(option);
            }
        }
        if !options.is_empty() {
            kept.push(if quoted.is_some() {
                format!("\"{options}\"")
            } else {
                options
            });
        }
    }
    changed.then(|| kept.join(" "))
}
