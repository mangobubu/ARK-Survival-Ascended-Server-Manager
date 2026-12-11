use crate::models::ASA_DEDICATED_SERVER_APP_ID;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

fn trim_detail(content: &str, fallback: &str) -> String {
    let detail = content
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .map(str::trim)
        .unwrap_or(fallback);
    detail.chars().take(500).collect()
}

pub(crate) fn app_update_outcome(line: &str) -> Option<bool> {
    let mut parts = line.trim().splitn(3, '\'');
    let prefix = parts.next()?;
    if parts.next()? != ASA_DEDICATED_SERVER_APP_ID {
        return None;
    }
    if prefix.eq_ignore_ascii_case("Error! App ")
        || prefix.eq_ignore_ascii_case("Error! Failed to install app ")
    {
        return Some(false);
    }
    prefix.eq_ignore_ascii_case("Success! App ").then_some(true)
}

pub(crate) fn is_retryable_steamcmd_configuration_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("missing configuration")
        && (lower.contains("failed to install app") || lower.contains("app_update"))
}

fn is_steamcmd_failure_detail(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("error!")
        || lower.contains("failed to install app")
        || lower.contains("missing configuration")
}

pub(crate) fn remember_tail(tail: &Arc<Mutex<VecDeque<String>>>, line: &str) {
    if let Ok(mut tail) = tail.lock() {
        // 客户端自更新的收尾输出可能淹没 app_update 的最终结果。
        if app_update_outcome(line).is_some() {
            tail.clear();
        } else if tail
            .back()
            .is_some_and(|last| app_update_outcome(last).is_some())
        {
            return;
        }
        if tail.len() >= 24 {
            tail.pop_front();
        }
        tail.push_back(line.to_string());
    }
}

pub(crate) fn tail_detail(tail: &Arc<Mutex<VecDeque<String>>>, fallback: &str) -> String {
    let detail = tail.lock().ok().and_then(|tail| {
        tail.iter()
            .rev()
            .find(|line| is_steamcmd_failure_detail(line))
            .or_else(|| tail.iter().rev().find(|line| !line.trim().is_empty()))
            .cloned()
    });
    let detail = detail.unwrap_or_else(|| fallback.to_string());
    trim_detail(&detail, fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 本次更新的终态不会被后续客户端输出冲掉() {
        let tail = Arc::default();
        let failure = "Error! App '2430930' state is 0x6 after update job.";
        remember_tail(&tail, failure);
        for _ in 0..30 {
            remember_tail(&tail, "Unloading Steam API...OK");
        }
        let detail = tail_detail(&tail, "");
        assert_eq!(detail, failure);
        assert_eq!(app_update_outcome(&detail), Some(false));
        remember_tail(&tail, "Success! App '2430930' fully installed.");
        assert_eq!(app_update_outcome(&tail_detail(&tail, "")), Some(true));
        assert_eq!(
            app_update_outcome("Error! App '1007' state is 0x6 after update job."),
            None
        );
    }
}
