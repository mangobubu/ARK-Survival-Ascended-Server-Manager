use crate::{
    ark_config_values::{number_u16, text},
    models::ServerInstance,
};
use serde_json::Value;

pub(crate) const LEGACY_QUERY_PORT_KEYS: &[(&str, &str)] = &[
    ("SessionSettings", "QueryPort"),
    ("ServerSettings", "QueryPort"),
];

pub(super) fn append_session_settings(
    lines: &mut Vec<String>,
    instance: &ServerInstance,
    config: &Value,
) {
    lines.extend([
        "[SessionSettings]".to_string(),
        format!(
            "SessionName={}",
            text(config, "sessionName", &instance.name)
        ),
        format!(
            "Port={}",
            number_u16(config, "gamePort", instance.game_port)
        ),
    ]);
}
