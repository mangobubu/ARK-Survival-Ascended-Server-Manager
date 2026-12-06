use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{Duration, SystemTime},
};

use super::LogDirectory;

static ENGINE_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\[[\d .:\-]+\]\s*)*(?:(?:Log\w+|Display|Warning|Verbose):\s*)*").unwrap()
});
static GAME_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{4}\.\d{2}\.\d{2}_\d{2}\.\d{2}\.\d{2}:\s*").unwrap());
static ACTIVITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(?:tribe\b|tribemember\b|day \d+,|admin\s*(?:cmd|command)\b|rcon\s+command\b)",
        r"|\b(?:was killed|died|froze|cryopodded|unfroze|tamed)\b|死亡|被击杀|冷冻仓|低温舱"
    ))
    .unwrap()
});

pub(super) fn activity_text<'a>(
    line: &'a str,
    source: LogDirectory,
    path: &Path,
) -> Option<&'a str> {
    if source == LogDirectory::CurseForge {
        return None;
    }
    let line = line.trim_start_matches('\u{feff}');
    let body = &line[ENGINE_PREFIX.find(line)?.end()..];
    // ASA 的游戏日志有独立于引擎的日期前缀，保留未枚举、模组和本地化操作的原文。
    if let Some(stamp) = GAME_DATE.find(body) {
        return Some(&body[stamp.end()..]);
    }
    let game_file = source == LogDirectory::Game
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|name| name.split_once('.'))
            .is_some_and(|(stem, _)| stem.eq_ignore_ascii_case("ServerGame"));
    (game_file
        || ACTIVITY.is_match(body)
        || line.contains("LogChat:")
        || line.contains("LogGameLog:"))
    .then_some(body)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct RecentActivity(VecDeque<Observation>);

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Observation {
    at: SystemTime,
    text: String,
    sources: Vec<PathBuf>,
    in_file: bool,
}

impl RecentActivity {
    /// 同一次操作可同时出现在 stdout、ShooterGame.log 和带日期的游戏日志。
    /// 一个来源连续写两次则是两条操作，各自匹配其余来源的副本。
    pub(super) fn observe(&mut self, path: &Path, in_file: bool, text: &str) -> (bool, bool) {
        let now = SystemTime::now();
        while self.0.front().is_some_and(|o| {
            now.duration_since(o.at)
                .map_or(true, |age| age > Duration::from_secs(3))
        }) {
            self.0.pop_front();
        }
        if let Some(seen) = self
            .0
            .iter_mut()
            .find(|o| o.text == text && !o.sources.iter().any(|p| p == path))
        {
            seen.sources.push(path.to_owned());
            let first_file = in_file && !seen.in_file;
            seen.in_file |= in_file;
            return (false, first_file);
        }
        if self.0.len() >= 256 {
            self.0.pop_front();
        }
        self.0.push_back(Observation {
            at: now,
            text: text.into(),
            sources: vec![path.to_owned()],
            in_file,
        });
        (true, in_file)
    }
}
