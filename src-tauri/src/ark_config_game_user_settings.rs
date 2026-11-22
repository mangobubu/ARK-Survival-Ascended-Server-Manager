use crate::ark_config_ini::overrides::{Section, append_optional_section, append_overrides};
use crate::{
    ark_config_mods::active_mod_ids,
    ark_config_values::append_custom_ini_settings,
    models::{ModItem, ServerInstance},
};
use serde_json::Value;

mod map_specific;
mod server_balance;
mod server_basics;
mod session_settings;

pub(crate) use map_specific::is_map_setting;
pub(crate) use session_settings::LEGACY_QUERY_PORT_KEYS;

pub(crate) fn render_game_user_settings(
    instance: &ServerInstance,
    config: &Value,
    mods: &[ModItem],
) -> String {
    let active_mods = active_mod_ids(&instance.map_code, mods).join(",");
    let mut lines = vec!["[ServerSettings]".to_string()];

    server_basics::append_basic_server_settings(&mut lines, instance, config);
    server_balance::append_balance_server_settings(&mut lines, config);
    map_specific::append_map_specific_settings(&mut lines, instance, config);
    lines.push(format!("ActiveMods={active_mods}"));
    append_overrides(&mut lines, Section::ServerSettings, config);
    append_custom_ini_settings(&mut lines, config, "customServerSettings");
    lines.push(String::new());
    session_settings::append_session_settings(&mut lines, instance, config);
    append_overrides(&mut lines, Section::SessionSettings, config);
    append_optional_section(&mut lines, Section::MultiHome, config);
    append_optional_section(&mut lines, Section::Ragnarok, config);
    append_optional_section(&mut lines, Section::MessageOfTheDay, config);
    lines.push(String::new());

    lines.join("\r\n")
}
