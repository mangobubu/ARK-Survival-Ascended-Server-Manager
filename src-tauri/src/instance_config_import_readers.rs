use crate::{
    instance_config_import_ini::{IniDocument, IniFile, IniSection},
    models::ModItem,
};
use serde_json::{Map, Value};

pub(crate) fn read_config_file(
    file: IniFile,
    text: &str,
    config: &mut Map<String, Value>,
    mods: &mut Vec<ModItem>,
    fields: &mut std::collections::BTreeSet<String>,
) -> Vec<IniSection> {
    let document = IniDocument::parse(file, text);
    match file {
        IniFile::User => read_game_user_settings(&document, config, mods),
        IniFile::Game => read_game_ini(&document, config),
        IniFile::Engine => read_engine_ini(&document, config),
    }
    if let Some(custom) = &document.custom {
        config.insert(file.custom().1.to_owned(), Value::String(custom.clone()));
    }
    crate::ark_config_ini::overrides::read_overrides(&document, file, config);
    fields.extend(document.fields.take());
    fields.insert(file.custom().1.to_owned());
    document.remaining(file)
}

mod engine_ini;
mod game_ini;
mod game_user_settings;

pub(crate) use engine_ini::read_engine_ini;
pub(crate) use game_ini::read_game_ini;
pub(crate) use game_user_settings::read_game_user_settings;

const SERVER_SETTINGS: &[&str] = &["ServerSettings"];
const SESSION_SETTINGS: &[&str] = &["SessionSettings", "ServerSettings"];
const GAME_SESSION_SETTINGS: &[&str] = &["/Script/Engine.GameSession", "ServerSettings"];
const GAME_MODE_SETTINGS: &[&str] = &["/Script/ShooterGame.ShooterGameMode", ""];
const ENGINE_IP_NET_DRIVER_SETTINGS: &[&str] = &["/Script/OnlineSubsystemUtils.IpNetDriver"];
