use crate::{
    ark_config_disk::{IniBackups, apply_files},
    ark_config_launch,
    models::{ModItem, ServerInstance},
};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct AppliedConfig {
    pub config: Value,
    pub(crate) backups: IniBackups,
    pub config_dir: PathBuf,
    pub game_user_settings_path: PathBuf,
    pub game_ini_path: PathBuf,
    pub engine_ini_path: PathBuf,
    pub launch_arguments: Vec<String>,
}

pub fn apply_instance_config(
    instance: &ServerInstance,
    config: &Value,
    mods: &[ModItem],
) -> Result<AppliedConfig, String> {
    apply_with_previous(instance, config, mods, None)
}

pub(crate) fn apply_with_previous(
    instance: &ServerInstance,
    config: &Value,
    mods: &[ModItem],
    previous: Option<&Value>,
) -> Result<AppliedConfig, String> {
    let config_dir = config_dir(instance);
    fs::create_dir_all(&config_dir)
        .map_err(|e| format!("无法创建 ARK 配置目录 {}：{e}", config_dir.display()))?;
    let game_user_settings_path = config_dir.join("GameUserSettings.ini");
    let game_ini_path = config_dir.join("Game.ini");
    let engine_ini_path = config_dir.join("Engine.ini");
    let (saved, backups) = apply_files(&config_dir, instance, config, mods, previous)?;

    Ok(AppliedConfig {
        config: saved,
        backups,
        config_dir,
        game_user_settings_path,
        game_ini_path,
        engine_ini_path,
        launch_arguments: build_launch_arguments(instance, config, mods),
    })
}

pub fn config_dir(instance: &ServerInstance) -> PathBuf {
    Path::new(&instance.install_path)
        .join("ShooterGame")
        .join("Saved")
        .join("Config")
        .join("WindowsServer")
}

pub fn saved_dir(instance: &ServerInstance) -> PathBuf {
    Path::new(&instance.install_path)
        .join("ShooterGame")
        .join("Saved")
}

pub(crate) fn server_binary_dir(root: &Path) -> PathBuf {
    root.join("ShooterGame").join("Binaries").join("Win64")
}

pub fn server_executable(instance: &ServerInstance) -> Option<PathBuf> {
    let dir = server_binary_dir(Path::new(&instance.install_path));
    [
        dir.join("ArkAscendedServer.exe"),
        dir.join("ShooterGameServer.exe"),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

pub fn build_launch_arguments(
    instance: &ServerInstance,
    config: &Value,
    mods: &[ModItem],
) -> Vec<String> {
    ark_config_launch::build_launch_arguments(instance, config, mods)
}

#[cfg(test)]
mod tests;
