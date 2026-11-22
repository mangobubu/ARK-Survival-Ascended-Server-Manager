use crate::{
    instance_config_import_ini::IniDocument,
    instance_config_import_mapping::{map_text, map_u16, map_u32},
};
use serde_json::{Map, Value};

use super::super::{GAME_SESSION_SETTINGS, SESSION_SETTINGS};

pub(super) fn read_session_settings(document: &IniDocument, config: &mut Map<String, Value>) {
    map_text(
        document,
        config,
        SESSION_SETTINGS,
        "SessionName",
        "sessionName",
    );

    map_u16(document, config, SESSION_SETTINGS, "Port", "gamePort");
    // 旧管理器把查询端口写入了 INI，读取时也要将它从待保留的配置项中排除。
    for &(section, key) in crate::ark_config_game_user_settings::LEGACY_QUERY_PORT_KEYS {
        document.get(&[section], key);
    }

    map_u32(
        document,
        config,
        GAME_SESSION_SETTINGS,
        "MaxPlayers",
        "maxPlayers",
    );
}
