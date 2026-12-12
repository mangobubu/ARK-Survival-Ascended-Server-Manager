use super::AppRuntime;
use crate::{
    app_logs::MAX_LOG_LINES,
    rcon_players::RconPlayer,
    server_player_events::{PlayerServerEvent, PlayerServerEventKind},
};
use std::{collections::VecDeque, sync::Arc};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PlayerPresenceChanges {
    pub(crate) joined: Vec<RconPlayer>,
    pub(crate) left: Vec<RconPlayer>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct InstancePlayerPresence {
    online: Vec<RconPlayer>,
    has_rcon_snapshot: bool,
    // 首次 RCON 快照只建立在线名单。实际收到的进退提示单独去重。
    last_events: VecDeque<(RconPlayer, PlayerServerEventKind)>,
}

impl InstancePlayerPresence {
    fn record_event(&mut self, player: &RconPlayer, kind: PlayerServerEventKind) -> bool {
        if let Some(index) = self
            .last_events
            .iter()
            .position(|(known, _)| known.matches(player))
        {
            if self.last_events[index].1 == kind {
                if self.last_events[index].0.identity.is_empty() && !player.identity.is_empty() {
                    self.last_events[index].0 = player.clone();
                }
                return false;
            }
            self.last_events.remove(index);
        }
        if self.last_events.len() == MAX_LOG_LINES {
            self.last_events.pop_front();
        }
        self.last_events.push_back((player.clone(), kind));
        true
    }

    fn reconcile(&mut self, players: Vec<RconPlayer>) -> PlayerPresenceChanges {
        let previous = std::mem::replace(&mut self.online, players);
        let had_rcon_snapshot = std::mem::replace(&mut self.has_rcon_snapshot, true);
        let previously_observed = |player: &RconPlayer| {
            had_rcon_snapshot
                || self
                    .last_events
                    .iter()
                    .any(|(known, _)| known.matches(player))
        };
        let mut changes = PlayerPresenceChanges {
            joined: self
                .online
                .iter()
                .filter(|player| {
                    previously_observed(player) && !contains_same_player(&previous, player)
                })
                .cloned()
                .collect(),
            left: previous
                .into_iter()
                .filter(|player| !contains_same_player(&self.online, player))
                .collect(),
        };
        changes
            .joined
            .retain(|player| self.record_event(player, PlayerServerEventKind::Joined));
        changes
            .left
            .retain(|player| self.record_event(player, PlayerServerEventKind::Left));
        changes
    }

    pub(crate) fn record_log(&mut self, event: &PlayerServerEvent) -> bool {
        let player = &event.player;
        let emit = self.record_event(player, event.kind);
        match event.kind {
            PlayerServerEventKind::Joined => {
                if !contains_same_player(&self.online, player) {
                    self.online.push(player.clone());
                }
            }
            PlayerServerEventKind::Left => {
                self.online.retain(|current| !current.matches(player));
            }
        }
        emit
    }
}

impl AppRuntime {
    pub(crate) fn apply_player_snapshot(
        &self,
        expected: &crate::models::ServerInstance,
        players: Vec<RconPlayer>,
    ) -> Result<(crate::models::ServerInstance, Vec<crate::models::LogLine>), String> {
        use crate::{app_logs::push_instance_status_logs, models::ServerStatus};
        let count = players.len() as u32;
        self.update_state(|data| {
            let index = data
                .instances
                .iter()
                .position(|i| i.id == expected.id)
                .ok_or_else(|| format!("未找到实例：{}", expected.id))?;
            let current = &data.instances[index];
            if current.status != ServerStatus::Running
                || current.pid != expected.pid
                || (current.players == count
                    && data
                        .online_players
                        .get(&expected.id)
                        .is_some_and(|p| p.has_rcon_snapshot && p.online == players))
            {
                return Ok((current.clone(), vec![]));
            }
            let next = Arc::make_mut(data);
            let presence = next.online_players.entry(expected.id.clone()).or_default();
            let changes = Arc::make_mut(presence).reconcile(players);
            next.instances[index].players = count;
            let updated = next.instances[index].clone();
            let mut logs = Vec::new();
            for (players, kind) in [
                (changes.joined, PlayerServerEventKind::Joined),
                (changes.left, PlayerServerEventKind::Left),
            ] {
                for player in players {
                    let event = PlayerServerEvent { player, kind };
                    logs.extend(push_instance_status_logs(
                        next,
                        &updated.name,
                        event.level(),
                        &event.message(),
                        None,
                    ));
                }
            }
            Ok((updated, logs))
        })
    }

    #[cfg(test)]
    pub(crate) fn reconcile_online_players(
        &self,
        id: &str,
        players: Vec<RconPlayer>,
    ) -> Result<PlayerPresenceChanges, String> {
        self.persist_change(|data| {
            let presence = data.online_players.entry(id.to_string()).or_default();
            if presence.has_rcon_snapshot && presence.online == players {
                return Ok(PlayerPresenceChanges::default());
            }
            Ok(Arc::make_mut(presence).reconcile(players))
        })
    }

    pub(crate) fn clear_online_players(&self, id: &str) -> Result<Vec<RconPlayer>, String> {
        self.update_state(|data| {
            if !data.online_players.contains_key(id) {
                return Ok(Vec::new());
            }
            Ok(Arc::make_mut(data)
                .online_players
                .remove(id)
                .map(|p| Arc::unwrap_or_clone(p).online)
                .unwrap_or_default())
        })
    }

    #[cfg(test)]
    fn record_player_log_event(&self, id: &str, event: &PlayerServerEvent) -> Result<bool, String> {
        self.persist_change(|data| {
            Ok(
                Arc::make_mut(data.online_players.entry(id.to_string()).or_default())
                    .record_log(event),
            )
        })
    }
}

fn contains_same_player(players: &[RconPlayer], target: &RconPlayer) -> bool {
    players.iter().any(|player| player.matches(target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_state::tests::test_runtime;

    #[test]
    fn 首次同步在线玩家只建立基线不写入进出事件() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = test_runtime(dir.path());
        let changes = runtime
            .reconcile_online_players(
                "island",
                vec![
                    RconPlayer::new("Mango", "steam-a"),
                    RconPlayer::new("Bob", "steam-b"),
                ],
            )
            .expect("同步在线玩家");

        assert!(changes.joined.is_empty());
        assert!(changes.left.is_empty());
    }

    #[test]
    fn 后续同步能识别新增和退出玩家() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = test_runtime(dir.path());
        runtime
            .reconcile_online_players(
                "island",
                vec![
                    RconPlayer::new("Mango", "steam-a"),
                    RconPlayer::new("Bob", "steam-b"),
                ],
            )
            .expect("建立基线");

        let changes = runtime
            .reconcile_online_players(
                "island",
                vec![
                    RconPlayer::new("Mango", "steam-a"),
                    RconPlayer::new("甜甜圈", "steam-c"),
                ],
            )
            .expect("同步在线玩家");

        assert_eq!(changes.joined, vec![RconPlayer::new("甜甜圈", "steam-c")]);
        assert_eq!(changes.left, vec![RconPlayer::new("Bob", "steam-b")]);
    }

    #[test]
    fn 先从服务端日志记录的玩家不会被后续_rcon_id_补全重复识别为加入() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = test_runtime(dir.path());
        assert!(
            runtime
                .record_player_log_event(
                    "island",
                    &PlayerServerEvent {
                        player: RconPlayer::name_only("Mango"),
                        kind: PlayerServerEventKind::Joined,
                    }
                )
                .expect("记录日志加入")
        );

        let changes = runtime
            .reconcile_online_players("island", vec![RconPlayer::new("Mango", "steam-a")])
            .expect("同步在线玩家");

        assert!(changes.joined.is_empty());
        assert!(changes.left.is_empty());
    }

    #[test]
    fn 首轮名单不吞掉真实加入且两种来源只报告一次进退() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = test_runtime(dir.path());
        let player = RconPlayer::new("ManGo", "test-id");
        let poll = |players| runtime.reconcile_online_players("island", players).unwrap();
        let log = |kind| {
            runtime
                .record_player_log_event(
                    "island",
                    &PlayerServerEvent {
                        player: RconPlayer::new("ManGo", "test-id"),
                        kind,
                    },
                )
                .unwrap()
        };
        use PlayerServerEventKind::{Joined, Left};

        assert_eq!(poll(vec![player.clone()]), PlayerPresenceChanges::default());
        assert!(log(Joined));
        assert!(!log(Joined));
        assert_eq!(poll(vec![]).left, vec![player.clone()]);
        assert!(!log(Left));
        assert_eq!(poll(vec![player.clone()]).joined, vec![player]);
        assert!(!log(Joined));
        assert!(log(Left));
        assert!(!log(Left));
        assert_eq!(poll(vec![]), PlayerPresenceChanges::default());
        assert!(log(Joined));
        runtime.clear_online_players("island").unwrap();
        assert!(log(Joined));
    }

    #[test]
    fn 同名不同账号分别记录且游戏与_rcon_按账号去重() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = test_runtime(dir.path());
        let first = RconPlayer::new("Human", "account-a");
        let second = RconPlayer::new("Human", "account-b");
        runtime.reconcile_online_players("island", vec![]).unwrap();
        let changes = runtime
            .reconcile_online_players("island", vec![first.clone(), second.clone()])
            .unwrap();
        assert_eq!(changes.joined, vec![first.clone(), second.clone()]);
        let same_account = PlayerServerEvent {
            player: RconPlayer::new("游戏显示名", "ACCOUNT-A"),
            kind: PlayerServerEventKind::Joined,
        };
        assert!(
            !runtime
                .record_player_log_event("island", &same_account)
                .unwrap()
        );
        let changes = runtime
            .reconcile_online_players("island", vec![second])
            .unwrap();
        assert_eq!(changes.left, vec![first]);
    }

    #[test]
    fn 单独出现的退出日志只报告一次且不影响其他实例() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = test_runtime(dir.path());
        let event = PlayerServerEvent {
            player: RconPlayer::name_only("ManGo"),
            kind: PlayerServerEventKind::Left,
        };
        runtime.reconcile_online_players("island", vec![]).unwrap();
        assert!(runtime.record_player_log_event("island", &event).unwrap());
        assert!(!runtime.record_player_log_event("island", &event).unwrap());
        assert!(runtime.record_player_log_event("valguero", &event).unwrap());
        let returning = RconPlayer::new("ManGo", "test-id");
        let changes = runtime
            .reconcile_online_players(
                "valguero",
                vec![RconPlayer::new("另一位玩家", "other-id"), returning.clone()],
            )
            .unwrap();
        assert_eq!(changes.joined, vec![returning]);
    }
}
