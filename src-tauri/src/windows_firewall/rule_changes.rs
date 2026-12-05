use super::FirewallRuleSpec;

#[derive(serde::Deserialize)]
pub(super) struct ExistingRule {
    name: String,
    protocol: String,
    local_ports: String,
    inbound: bool,
    allow: bool,
    enabled: bool,
    profiles: i32,
}

impl ExistingRule {
    fn matches(&self, spec: &FirewallRuleSpec) -> bool {
        // Windows 可用全部位或域、专用、公用三个位表示所有网络配置文件。
        const ALL_NETWORK_PROFILES: i32 = 1 | 2 | 4;
        self.inbound
            && self.allow
            && self.enabled
            && self.profiles & ALL_NETWORK_PROFILES == ALL_NETWORK_PROFILES
            && self.protocol == spec.summary.protocol
            && self.local_ports.parse::<u16>() == Ok(spec.summary.port)
    }
}

#[cfg(all(windows, not(test)))]
pub(super) fn read_rules(
    specs: &[FirewallRuleSpec],
    legacy_query_rule: Option<&str>,
) -> Result<Vec<ExistingRule>, String> {
    use crate::reverse_proxy_runtime::{command_output_detail, hide_console_window};
    use std::process::Command;

    let names: Vec<_> = specs
        .iter()
        .map(|spec| spec.name.as_str())
        .chain(legacy_query_rule)
        .collect();
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let mut command = Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("read_rules.ps1"),
        ])
        .env(
            "ASA_FIREWALL_RULE_NAMES",
            serde_json::to_string(&names).map_err(|error| error.to_string())?,
        );
    hide_console_window(&mut command);
    let output = command
        .output()
        .map_err(|error| format!("无法读取 Windows 防火墙规则：{error}"))?;
    if !output.status.success() {
        return Err(format!(
            "无法读取 Windows 防火墙规则：{}",
            command_output_detail(&output)
        ));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("无法解析 Windows 防火墙规则：{error}"))
}

pub(super) fn pending_commands(
    specs: &[FirewallRuleSpec],
    legacy_query_rule: Option<&str>,
    existing: &[ExistingRule],
) -> Vec<(String, Vec<String>)> {
    let mut commands = Vec::new();
    for spec in specs {
        let mut named = existing
            .iter()
            .filter(|rule| rule.name == spec.name)
            .peekable();
        let args = if named.peek().is_none() {
            spec.add_args()
        } else if named.all(|rule| rule.matches(spec)) {
            continue;
        } else {
            spec.set_args()
        };
        let label = format!(
            "{} {} {}",
            spec.summary.label, spec.summary.protocol, spec.summary.port
        );
        commands.push((label, args));
    }
    if let Some(name) = legacy_query_rule
        && existing
            .iter()
            .any(|rule| rule.name == name && rule.inbound && rule.protocol == "UDP")
    {
        commands.push((
            name.to_string(),
            vec![
                "advfirewall".into(),
                "firewall".into(),
                "delete".into(),
                "rule".into(),
                format!("name={name}"),
                "dir=in".into(),
                "protocol=UDP".into(),
            ],
        ));
    }
    commands
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game_rule() -> ExistingRule {
        ExistingRule {
            name: "Game UDP".into(),
            protocol: "UDP".into(),
            local_ports: "7777".into(),
            inbound: true,
            allow: true,
            enabled: true,
            profiles: i32::MAX,
        }
    }

    #[test]
    fn 重复安装更新时已匹配的规则没有写入命令() {
        let specs = [
            FirewallRuleSpec::new("Game UDP".into(), "游戏".into(), "UDP", 7777),
            FirewallRuleSpec::new("RCON TCP".into(), "RCON".into(), "TCP", 27020),
        ];
        let existing = [
            game_rule(),
            ExistingRule {
                name: "RCON TCP".into(),
                protocol: "TCP".into(),
                local_ports: "27020".into(),
                profiles: 7,
                ..game_rule()
            },
        ];
        assert!(pending_commands(&specs, Some("Query UDP"), &existing).is_empty());
    }

    #[test]
    fn 仅修正与目标不符的规则属性() {
        let specs = [FirewallRuleSpec::new(
            "Game UDP".into(),
            "游戏".into(),
            "UDP",
            7777,
        )];
        for changed in [
            ExistingRule {
                local_ports: "7778".into(),
                ..game_rule()
            },
            ExistingRule {
                local_ports: "7777,7778".into(),
                ..game_rule()
            },
            ExistingRule {
                protocol: "TCP".into(),
                ..game_rule()
            },
            ExistingRule {
                inbound: false,
                ..game_rule()
            },
            ExistingRule {
                allow: false,
                ..game_rule()
            },
            ExistingRule {
                enabled: false,
                ..game_rule()
            },
            ExistingRule {
                profiles: 3,
                ..game_rule()
            },
        ] {
            let commands = pending_commands(&specs, None, &[game_rule(), changed]);
            assert_eq!(commands.len(), 1);
            assert_eq!(commands[0].1, specs[0].set_args());
        }
    }

    #[test]
    fn 补建缺失规则且只清理同名旧入站_udp_规则() {
        let specs = [FirewallRuleSpec::new(
            "Game UDP".into(),
            "游戏".into(),
            "UDP",
            7777,
        )];
        let legacy = || ExistingRule {
            name: "Query UDP".into(),
            ..game_rule()
        };
        let commands = pending_commands(&specs, Some("Query UDP"), &[legacy()]);
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0].1, specs[0].add_args());
        assert_eq!(
            commands[1].1,
            [
                "advfirewall",
                "firewall",
                "delete",
                "rule",
                "name=Query UDP",
                "dir=in",
                "protocol=UDP",
            ]
        );

        let unrelated = [
            ExistingRule {
                inbound: false,
                ..legacy()
            },
            ExistingRule {
                protocol: "TCP".into(),
                ..legacy()
            },
        ];
        assert!(pending_commands(&[], Some("Query UDP"), &unrelated).is_empty());
    }
}
