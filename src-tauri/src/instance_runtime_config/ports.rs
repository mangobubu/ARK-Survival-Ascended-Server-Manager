use crate::models::{ServerInstance, SuggestedInstancePorts};
use std::net::{TcpListener, UdpSocket};

pub(crate) fn ensure_port_available(
    instances: &[ServerInstance],
    port: u16,
    label: &str,
) -> Result<(), String> {
    if instance_uses_port(instances, port) {
        return Err(format!("{label} {port} 已被其他实例占用"));
    }
    if let Some(reason) = system_port_unavailable_reason(port) {
        return Err(format!("{label} {port} 不可用：{reason}"));
    }
    Ok(())
}

pub(crate) fn instance_uses_port(instances: &[ServerInstance], port: u16) -> bool {
    instances
        .iter()
        .any(|item| item.game_port == port || item.rcon_port == port)
}

pub(crate) fn validate_port_kind(port_kind: &str) -> Result<(), String> {
    match port_kind {
        "gamePort" | "rconPort" => Ok(()),
        _ => Err(format!("未知端口类型：{port_kind}")),
    }
}

pub(crate) fn suggest_instance_ports(instances: &[ServerInstance]) -> SuggestedInstancePorts {
    let last = instances.last();
    let next = |previous: Option<u16>, first: u16, reserved: Option<u16>| {
        let start = previous.map_or(u32::from(first), |port| u32::from(port) + 10);
        (start..=u32::from(u16::MAX))
            .step_by(10)
            .map(|port| port as u16)
            .find(|&port| {
                port >= 1024
                    && Some(port) != reserved
                    && !instance_uses_port(instances, port)
                    && system_port_unavailable_reason(port).is_none()
            })
    };
    let game_port = next(last.map(|item| item.game_port), 7867, None);
    SuggestedInstancePorts {
        game_port,
        rcon_port: next(last.map(|item| item.rcon_port), 32340, game_port),
    }
}

pub(crate) fn system_port_unavailable_reason(port: u16) -> Option<String> {
    let tcp_listener = match TcpListener::bind(("0.0.0.0", port)) {
        Ok(listener) => listener,
        Err(error) => return Some(format!("TCP 绑定失败：{error}")),
    };
    drop(tcp_listener);

    let udp_socket = match UdpSocket::bind(("0.0.0.0", port)) {
        Ok(socket) => socket,
        Err(error) => return Some(format!("UDP 绑定失败：{error}")),
    };
    drop(udp_socket);

    None
}
