use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ServerStatus {
    Running,
    #[default]
    Stopped,
    Stopping,
    Starting,
    Queued,
    Updating,
    BackingUp,
    Error,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInstance {
    pub id: String,
    pub name: String,
    pub map: String,
    pub map_code: String,
    pub mode: String,
    pub status: ServerStatus,
    pub game_port: u16,
    pub players: u32,
    pub max_players: u32,
    pub install_path: String,
    pub rcon_port: u16,
    pub cluster_id: String,
    pub description: String,
    pub pid: Option<u32>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub memory_usage_bytes: Option<u64>,
    pub last_started_at: Option<String>,
    pub last_stopped_at: Option<String>,
    #[serde(default)]
    pub server_version: String,
    pub version_state: String,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub server_api_installed: Option<bool>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub server_api_version: Option<String>,
    pub last_error: Option<String>,
    #[serde(default)]
    pub skip_auto_update_on_start_once: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddInstancePayload {
    pub id: Option<String>,
    pub name: String,
    pub map: String,
    pub map_code: String,
    pub mode: String,
    pub status: Option<ServerStatus>,
    pub game_port: u16,
    pub players: Option<u32>,
    pub max_players: u32,
    pub install_path: String,
    pub rcon_port: u16,
    pub cluster_id: String,
    pub cluster_dir_override: Option<String>,
    pub server_password: String,
    pub admin_password: String,
    pub auto_install: bool,
    pub description: String,
    pub imported_config: Option<Value>,
    pub imported_mods: Option<Vec<ModItem>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct InstanceMapEdit {
    pub name: String,
    pub code: String,
}

impl InstanceMapEdit {
    pub(crate) fn normalized(&self) -> Result<(&str, &str), String> {
        let code = self.code.trim();
        if code.is_empty()
            || !code
                .chars()
                .all(|ch| ch.is_alphanumeric() || "_./-".contains(ch))
        {
            return Err("请输入单个地图关卡名或游戏资源路径".into());
        }
        let name = self.name.trim();
        Ok((if name.is_empty() { code } else { name }, code))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateInstancePayload {
    pub name: String,
    pub map: InstanceMapEdit,
    pub install_path: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestedInstancePorts {
    pub game_port: Option<u16>,
    pub rcon_port: Option<u16>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceDetailsEdits {
    pub map: Option<InstanceMapEdit>,
    pub install_path: Option<String>,
    pub description: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct InstanceConfigDraft {
    pub config: Value,
    pub mods: Vec<ModItem>,
    #[serde(default)]
    pub details: InstanceDetailsEdits,
}

impl InstanceConfigDraft {
    pub fn new(config: Value, mods: Vec<ModItem>, details: Option<InstanceDetailsEdits>) -> Self {
        Self {
            config,
            mods,
            details: details.unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortCheckResult {
    pub port: u16,
    pub available: bool,
    pub exists: bool,
    pub suggested_port: Option<u16>,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModItem {
    pub id: String,
    pub name: String,
    pub version: String,
    pub size: String,
    pub enabled: bool,
    pub update_available: Option<bool>,
}
