mod booleans;
mod numbers;
mod session;
mod text_fields;

use super::SERVER_SETTINGS;
use crate::{
    instance_config_import_ini::IniDocument, instance_config_import_mapping::parse_active_mods,
    models::ModItem,
};
use serde_json::{Map, Value};

pub(crate) fn read_game_user_settings(
    document: &IniDocument,
    config: &mut Map<String, Value>,
    mods: &mut Vec<ModItem>,
) {
    session::read_session_settings(document, config);
    text_fields::read_text_fields(document, config);
    numbers::read_numeric_settings(document, config);
    booleans::read_boolean_settings(document, config);
    if let Some(active_mods) = document.get(SERVER_SETTINGS, "ActiveMods") {
        document.track_field("activeMods");
        *mods = parse_active_mods(active_mods);
    }
}
