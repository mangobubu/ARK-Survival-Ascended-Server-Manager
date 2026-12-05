use crate::{ark_config, models::ServerInstance, server_log::read_recent_file_text};
use regex::Regex;
use std::{collections::HashMap, fs, path::Path, sync::LazyLock, time::SystemTime};

const HOST: &str = "83374.api.curseforge.com";
const LOG_BYTES: u64 = 128 * 1024;
static REQUEST_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bLogHttp:\s*(?:[a-z]+:\s*)?(0x[0-9a-f]+|[0-9a-f]{8,16})\s*:").unwrap()
});
static URL_HOST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bhttps?://([a-z0-9.-]+)").unwrap());
static NETWORK_CODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?ix)\b((?:lib)?curl\s+error|curlcode|winhttp(?:\s+error)?|winsock(?:\s+error)?|",
        r"WSAGetLastError|GetLastError|HRESULT|TLS\s+alert|os\s+error|",
        r"HTTP(?:/[0-9.]+|\s+response)?(?:\s*status)?(?:\s*code)?|response\s*code|",
        r"failed\s+to\s+send\s+request\s+to\s+server\s+with\s+error)",
        r"\s*[:=]?\s*(0x[0-9a-f]{1,8}|[0-9]{1,10})\b",
    ))
    .unwrap()
});

fn current_log(path: &Path, started_at: SystemTime) -> Option<String> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    if modified < started_at {
        return None;
    }
    read_recent_file_text(path, LOG_BYTES).ok()
}

pub(super) fn startup_diagnosis(
    instance: &ServerInstance,
    started_at: SystemTime,
) -> Option<String> {
    let game = current_log(
        &ark_config::saved_dir(instance).join("Logs/ShooterGame.log"),
        started_at,
    );
    let sdk_logs = ark_config::server_binary_dir(Path::new(&instance.install_path))
        .join("ShooterGame/ModsUserData/logs");
    let sdk = fs::read_dir(sdk_logs)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("game_83374_") && name.ends_with(".log")
        })
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .filter(|(modified, _)| *modified >= started_at)
        .max_by_key(|(modified, _)| *modified)
        .and_then(|(_, path)| current_log(&path, started_at));
    diagnose(game.as_deref(), sdk.as_deref())
}

fn query_failed(line: &str) -> bool {
    line.contains("Error querying server mods") && line.contains("serverUnreachable")
}

fn request_id(line: &str) -> Option<&str> {
    Some(REQUEST_ID.captures(line)?.get(1)?.as_str())
}

fn diagnose(game: Option<&str>, sdk: Option<&str>) -> Option<String> {
    let mut failed = false;
    let mut codes = Vec::new();
    for log in [game, sdk].into_iter().flatten() {
        let log = log.rsplit("Log file open,").next().unwrap_or(log);
        let lines: Vec<_> = log.lines().collect();
        let marker = lines.iter().rposition(|line| query_failed(line));
        failed |= marker.is_some();
        let at = marker.unwrap_or(lines.len());
        let nearby = &lines[at.saturating_sub(64)..(at + 65).min(lines.len())];
        // UE 的同一请求可能分行输出目标 URL 和 libcurl 错误；其他服务也使用 LogHttp。
        let mut requests = HashMap::new();
        for line in nearby {
            if let (Some(id), Some(url)) = (request_id(line), URL_HOST.captures(line)) {
                let matches = url[1].eq_ignore_ascii_case(HOST);
                requests
                    .entry(id)
                    .and_modify(|same| *same &= matches)
                    .or_insert(matches);
            }
        }
        for line in nearby {
            let target_url = URL_HOST
                .captures(line)
                .is_some_and(|url| url[1].eq_ignore_ascii_case(HOST));
            if !query_failed(line)
                && !target_url
                && !request_id(line).is_some_and(|id| requests.get(id) == Some(&true))
            {
                continue;
            }
            for pair in NETWORK_CODE.captures_iter(line) {
                let (label, code) = (&pair[1], &pair[2]);
                let lower = label.to_ascii_lowercase();
                let is_http = lower.starts_with("http")
                    || lower.starts_with("response")
                    || lower.starts_with("failed to send");
                let evidence = if is_http {
                    match code.parse::<u16>() {
                        Ok(0) => "未收到 HTTP 响应（HTTP code 0）".to_owned(),
                        Ok(status @ 400..=599) => format!("HTTP {status}"),
                        _ => continue,
                    }
                } else if code != "0" {
                    format!("{label} {code}")
                } else {
                    continue;
                };
                if !codes.contains(&evidence) {
                    codes.push(evidence);
                }
            }
        }
    }
    failed.then(|| {
        let detail = if codes.is_empty() {
            "本次游戏日志仅返回 serverUnreachable。可在下一次启动前运行 Trace-CurseForgeStartup.ps1 采集 Windows 网络事件".to_owned()
        } else {
            format!("本次游戏请求记录了 {}", codes.join("、"))
        };
        format!("CurseForge 模组查询失败（{HOST}）。{detail}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAILURE: &str =
        "LogCFCore: Error: Error querying server mods: ApiError: Failed (serverUnreachable)";

    #[test]
    fn correlates_only_the_curseforge_request_and_reports_its_numeric_codes() {
        let log = format!(
            "LogHttp: Warning: 0xabc: URL: https://{HOST}/v1/mods\n\
             LogHttp: Warning: 0xdef: request failed, libcurl error: 7\n\
             LogHttp: Warning: 0xabc: request failed, libcurl error: 35\n\
             LogHttp: Warning: 0xabc: HTTP code: 0\n{FAILURE}"
        );
        let diagnosis = diagnose(Some(&log), None).unwrap();
        assert!(diagnosis.contains("libcurl error 35") && diagnosis.contains("HTTP code 0"));
        assert!(!diagnosis.contains("libcurl error 7"));
        let sdk = format!("{FAILURE} HTTP status: 503, WinHttp error: 12030, HRESULT=0x80072EFE");
        let diagnosis = diagnose(None, Some(&sdk)).unwrap();
        for expected in ["HTTP 503", "WinHttp error 12030", "HRESULT 0x80072EFE"] {
            assert!(diagnosis.contains(expected));
        }
    }

    #[test]
    fn missing_numeric_evidence_and_other_crashes_are_distinct() {
        assert!(
            diagnose(Some(FAILURE), None)
                .unwrap()
                .contains("仅返回 serverUnreachable")
        );
        assert!(diagnose(Some("Requested mods failed to load on server."), None).is_none());
        let previous = format!("{FAILURE}\nLog file open, 12/05/26\nunrelated crash");
        assert!(diagnose(Some(&previous), None).is_none());
    }

    #[test]
    fn windows_request_handles_do_not_mix_hosts_or_reused_addresses() {
        let log = format!(
            "LogHttp: Warning: 000002ADBFF00001: URL: https://{HOST}/v1/mods\n\
             LogHttp: Warning: 000002ADBFF00001: libcurl error: 28\n{FAILURE}"
        );
        assert!(
            diagnose(Some(&log), None)
                .unwrap()
                .contains("libcurl error 28")
        );
        let mixed = format!("{log}\nLogHttp: Warning: 000002ADBFF00001: URL: https://example.test");
        assert!(
            !diagnose(Some(&mixed), None)
                .unwrap()
                .contains("libcurl error 28")
        );
    }

    #[test]
    fn startup_checks_only_logs_written_by_the_current_attempt() {
        use crate::{app_state::tests::test_instance, models::ServerStatus};
        use std::time::{Duration, UNIX_EPOCH};
        let dir = tempfile::tempdir().unwrap();
        let mut instance = test_instance("test", ServerStatus::Starting);
        instance.install_path = dir.path().to_string_lossy().into_owned();
        let logs = ark_config::saved_dir(&instance).join("Logs");
        let sdk = ark_config::server_binary_dir(dir.path()).join("ShooterGame/ModsUserData/logs");
        fs::create_dir_all(&logs).unwrap();
        fs::create_dir_all(&sdk).unwrap();
        let native = sdk.join("game_83374_test.log");
        fs::write(&native, format!("{FAILURE} HTTP 503")).unwrap();
        fs::File::options()
            .write(true)
            .open(&native)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000))
            .unwrap();
        let started = SystemTime::now() - Duration::from_secs(1);
        assert!(startup_diagnosis(&instance, started).is_none());
        fs::write(logs.join("ShooterGame.log"), FAILURE).unwrap();
        assert!(
            !startup_diagnosis(&instance, started)
                .unwrap()
                .contains("503")
        );
        fs::write(&native, format!("{FAILURE} HTTP 502")).unwrap();
        assert!(
            startup_diagnosis(&instance, started)
                .unwrap()
                .contains("HTTP 502")
        );
    }
}
