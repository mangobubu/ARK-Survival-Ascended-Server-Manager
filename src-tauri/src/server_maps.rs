use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServerMap {
    pub code: String,
    pub name: String,
    pub required_mod: Option<String>,
}

pub(crate) static MAPS: LazyLock<Vec<ServerMap>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../src/serverMaps.json"))
        .expect("内置 ASA 地图表格式无效")
});
