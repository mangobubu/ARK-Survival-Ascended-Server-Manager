use crate::rcon_players::{RconPlayer, split_player_identity};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum PlayerServerEventKind {
    Joined,
    Left,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlayerServerEvent {
    pub(crate) player: RconPlayer,
    pub(crate) kind: PlayerServerEventKind,
}

impl PlayerServerEvent {
    pub(crate) fn level(&self) -> &'static str {
        match self.kind {
            PlayerServerEventKind::Joined => "success",
            PlayerServerEventKind::Left => "info",
        }
    }

    pub(crate) fn message(&self) -> String {
        match self.kind {
            PlayerServerEventKind::Joined => format!("{} 加入了服务器", self.player.name),
            PlayerServerEventKind::Left => format!("{} 退出了服务器", self.player.name),
        }
    }
}

const JOINED_BEFORE_MARKERS: &[&str] = &[
    " has joined the server",
    " has joined server",
    " joined this ark",
    " joined the server",
    " joined server",
    " joined the game",
    " logged in",
];

const LEFT_BEFORE_MARKERS: &[&str] = &[
    " has left the server",
    " has left server",
    " left this ark",
    " left the server",
    " left server",
    " left the game",
    " logged out",
];

const JOINED_AFTER_MARKERS: &[&str] = &["join succeeded:"];

// 只匹配行首的引擎时间、帧号、游戏日志时间和日志类别，玩家信息也可能含有方括号和冒号。
static SERVER_LOG_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:\[[0-9 .:\-]+\]\s*)*",
        r"(?:(?:[0-9]{4}\.[0-9]{2}\.[0-9]{2}_[0-9]{2}\.[0-9]{2}\.[0-9]{2}|",
        r"Log[A-Za-z0-9_]*|Display|Verbose|VeryVerbose|Warning|Server):\s*)*"
    ))
    .unwrap()
});

pub(crate) fn parse_player_server_event(line: &str) -> Option<PlayerServerEvent> {
    let normalized = line.to_ascii_lowercase();

    parse_after_marker(
        line,
        &normalized,
        JOINED_AFTER_MARKERS,
        PlayerServerEventKind::Joined,
    )
    .or_else(|| {
        parse_before_marker(
            line,
            &normalized,
            JOINED_BEFORE_MARKERS,
            PlayerServerEventKind::Joined,
        )
    })
    .or_else(|| {
        parse_before_marker(
            line,
            &normalized,
            LEFT_BEFORE_MARKERS,
            PlayerServerEventKind::Left,
        )
    })
}

fn parse_before_marker(
    line: &str,
    normalized: &str,
    markers: &[&str],
    kind: PlayerServerEventKind,
) -> Option<PlayerServerEvent> {
    markers.iter().find_map(|marker| {
        let index = normalized.find(marker)?;
        let player = parse_log_player(&line[..index], true)?;
        Some(PlayerServerEvent { player, kind })
    })
}

fn parse_after_marker(
    line: &str,
    normalized: &str,
    markers: &[&str],
    kind: PlayerServerEventKind,
) -> Option<PlayerServerEvent> {
    markers.iter().find_map(|marker| {
        let index = normalized.find(marker)?;
        let start = index + marker.len();
        let player = parse_log_player(&line[start..], false)?;
        Some(PlayerServerEvent { player, kind })
    })
}

fn parse_log_player(raw: &str, strip_log_prefix: bool) -> Option<RconPlayer> {
    let mut candidate = raw.trim();
    if strip_log_prefix {
        candidate = strip_server_log_prefix(candidate);
    }
    // ASA 已用身份字段界定了完整的显示名，括号、空格和标点也可能属于名字。
    if let Some((name, id)) = split_player_identity(candidate) {
        return is_valid_player_name(name).then(|| RconPlayer::new(name, id));
    }
    candidate = strip_player_word(candidate);
    candidate = strip_wrapping_marks(candidate);
    candidate = strip_player_details(candidate);
    candidate = strip_wrapping_marks(candidate);

    if is_valid_player_name(candidate) {
        Some(RconPlayer::name_only(candidate))
    } else {
        None
    }
}

fn strip_server_log_prefix(raw: &str) -> &str {
    let raw = raw.trim_start_matches('\u{feff}').trim_start();
    SERVER_LOG_PREFIX
        .find(raw)
        .map_or(raw, |prefix| &raw[prefix.end()..])
}

fn strip_player_word(raw: &str) -> &str {
    raw.strip_prefix("Player ")
        .or_else(|| raw.strip_prefix("player "))
        .unwrap_or(raw)
        .trim()
}

fn strip_wrapping_marks(raw: &str) -> &str {
    raw.trim()
        .trim_matches(['\'', '"', '`', '“', '”', '‘', '’', ' ', '\t'])
        .trim_end_matches(['.', '!', ',', ';'])
        .trim()
}

fn strip_player_details(raw: &str) -> &str {
    let mut end = raw.len();
    for marker in [
        " [",
        " (",
        " - ",
        "\t",
        " UniqueNetId",
        " SteamID",
        " EOSID",
    ] {
        if let Some(index) = raw.find(marker) {
            end = end.min(index);
        }
    }
    raw[..end].trim()
}

fn is_valid_player_name(candidate: &str) -> bool {
    if candidate.is_empty() || candidate.len() > 80 {
        return false;
    }

    let normalized = candidate.to_ascii_lowercase();
    ![
        "connection",
        "netdriver",
        "socket",
        "unet",
        "lognet",
        "logshooter",
    ]
    .iter()
    .any(|blocked| normalized.contains(blocked))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_joined_this_ark_game_log() {
        let parsed = parse_player_server_event(
            "[2026.07.09-03.31.07:000][123]LogShooterGame: Mango joined this ARK!",
        )
        .expect("应识别加入日志");

        assert_eq!(parsed.player.name, "Mango");
        assert_eq!(parsed.kind, PlayerServerEventKind::Joined);
        assert_eq!(parsed.message(), "Mango 加入了服务器");
    }

    #[test]
    fn parses_quoted_player_joined_server_log() {
        let parsed = parse_player_server_event("LogShooterGame: Player '甜甜圈' joined the server")
            .expect("应识别带引号的加入日志");

        assert_eq!(parsed.player.name, "甜甜圈");
        assert_eq!(parsed.kind, PlayerServerEventKind::Joined);
    }

    #[test]
    fn parses_join_succeeded_log() {
        let parsed = parse_player_server_event("LogNet: Join succeeded: Tribe Runner")
            .expect("应识别 Join succeeded 加入日志");

        assert_eq!(parsed.player.name, "Tribe Runner");
        assert_eq!(parsed.kind, PlayerServerEventKind::Joined);
    }

    #[test]
    fn parses_left_this_ark_game_log() {
        let parsed = parse_player_server_event("Mango left this ARK!").expect("应识别退出日志");

        assert_eq!(parsed.player.name, "Mango");
        assert_eq!(parsed.kind, PlayerServerEventKind::Left);
        assert_eq!(parsed.message(), "Mango 退出了服务器");
    }

    #[test]
    fn parses_asa_file_join_and_leave_with_player_identity() {
        for (suffix, kind) in [
            ("joined this ARK!", PlayerServerEventKind::Joined),
            ("left this ARK!", PlayerServerEventKind::Left),
        ] {
            let line = format!(
                "[2026.12.05-15.33.02:487][356]2026.12.05_15.33.02: ManGo [UniqueNetId:0123abcd Platform:None] {suffix}"
            );
            let event = parse_player_server_event(&line).unwrap();
            assert_eq!(event.player, RconPlayer::new("ManGo", "0123abcd"));
            assert_eq!(event.kind, kind);
        }
    }

    #[test]
    fn preserves_punctuation_in_names_and_ignores_identity_without_a_name() {
        let prefix = "[2026.12.05-15.33.02:487] [ 42]LogShooterGame: Display: ";
        let suffix = "[UniqueNetId:0123abcd Platform:PC] joined this ARK!";
        let name = "[007] 方舟: 旅人 [CN] - 北区!";
        let event = parse_player_server_event(&format!("{prefix}{name} {suffix}")).unwrap();
        assert_eq!(event.player, RconPlayer::new(name, "0123abcd"));
        assert!(parse_player_server_event(&format!("{prefix}{suffix}")).is_none());
    }

    #[test]
    fn parses_logged_out_log() {
        let parsed = parse_player_server_event("LogShooterGame: Player 'Mango' logged out")
            .expect("应识别登出日志");

        assert_eq!(parsed.player.name, "Mango");
        assert_eq!(parsed.kind, PlayerServerEventKind::Left);
    }

    #[test]
    fn ignores_unrelated_server_logs() {
        assert!(parse_player_server_event("No Players Connected").is_none());
        assert!(
            parse_player_server_event(
                "Current ARK Official Server Network Servers Version: v89.24"
            )
            .is_none()
        );
    }
}
