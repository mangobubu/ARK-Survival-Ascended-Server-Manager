use serde::Serialize;
use std::net::IpAddr;

#[derive(Serialize)]
pub(crate) struct HostNetworkInterface {
    name: String,
    connected: bool,
    addresses: Vec<IpAddr>,
}

#[cfg(windows)]
fn read_interfaces() -> Result<Vec<HostNetworkInterface>, String> {
    let adapters = ipconfig::get_adapters().map_err(|e| format!("读取主机网卡失败：{e}"))?;
    Ok(adapters
        .into_iter()
        .map(|adapter| {
            let mut addresses = adapter.ip_addresses().to_vec();
            addresses.sort_unstable();
            addresses.dedup();
            HostNetworkInterface {
                name: adapter.friendly_name().to_owned(),
                connected: adapter.oper_status() == ipconfig::OperStatus::IfOperStatusUp,
                addresses,
            }
        })
        .collect())
}

#[tauri::command]
pub(crate) async fn list_host_network_interfaces() -> Result<Vec<HostNetworkInterface>, String> {
    #[cfg(windows)]
    {
        tokio::task::spawn_blocking(read_interfaces)
            .await
            .map_err(|e| format!("读取主机网卡的任务失败：{e}"))?
    }
    #[cfg(not(windows))]
    Err("目前仅支持在 Windows 主机上读取网卡".to_string())
}
