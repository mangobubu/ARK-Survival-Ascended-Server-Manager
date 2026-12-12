use crate::{
    app_state::AppRuntime,
    instance_runtime_config::{
        instance_uses_port, suggest_instance_ports, system_port_unavailable_reason,
        validate_port_kind,
    },
    models::{PortCheckResult, SuggestedInstancePorts},
};

impl AppRuntime {
    pub fn suggest_instance_ports(&self) -> Result<SuggestedInstancePorts, String> {
        Ok(suggest_instance_ports(&self.read_state()?.instances))
    }

    pub fn check_instance_port(
        &self,
        port: u16,
        port_kind: &str,
    ) -> Result<PortCheckResult, String> {
        validate_port_kind(port_kind)?;
        if port < 1024 {
            return Ok(PortCheckResult {
                port,
                available: false,
                exists: false,
                suggested_port: None,
                reason: Some("端口必须在 1024-65535 范围内".to_string()),
            });
        }

        let data = self.read_state()?;
        let exists = instance_uses_port(&data.instances, port);
        if exists {
            let ports = suggest_instance_ports(&data.instances);
            let suggested_port = if port_kind == "gamePort" {
                ports.game_port
            } else {
                ports.rcon_port
            };
            return Ok(PortCheckResult {
                port,
                available: false,
                exists,
                suggested_port,
                reason: Some(format!("端口 {port} 已被其他实例占用")),
            });
        }

        let reason = system_port_unavailable_reason(port);
        Ok(PortCheckResult {
            port,
            available: reason.is_none(),
            exists,
            suggested_port: None,
            reason,
        })
    }
}
