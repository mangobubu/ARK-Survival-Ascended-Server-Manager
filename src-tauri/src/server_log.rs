use std::{
    collections::VecDeque,
    io::{Read, Seek, SeekFrom},
    path::Path,
    time::{Duration, SystemTime},
};

pub(crate) fn read_recent_file_text(path: &Path, max_bytes: u64) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let start = file.metadata()?.len().saturating_sub(max_bytes);
    file.seek(SeekFrom::Start(start))?;
    let mut buffer = Vec::new();
    file.take(max_bytes).read_to_end(&mut buffer)?;
    Ok(crate::instance_config_import_ini::decode_config_bytes(
        &buffer,
    ))
}

const SERVER_LOG_DEDUPE_WINDOW: Duration = Duration::from_millis(1_500);
const SERVER_LOG_DEDUPE_LIMIT: usize = 256;

pub(crate) type RecentServerLogs = VecDeque<(SystemTime, String)>;

pub(crate) fn classify_server_log_level(line: &str, fallback_level: &'static str) -> &'static str {
    let normalized = line.to_ascii_lowercase();
    if is_error_server_log(&normalized) {
        return "error";
    }
    if is_warn_server_log(&normalized) {
        return "warn";
    }
    if is_plain_server_log(&normalized) {
        return "info";
    }
    fallback_level
}

fn is_plain_server_log(normalized: &str) -> bool {
    normalized.contains(" i ")
        || normalized.contains(" d ")
        || normalized.contains(" info/")
        || normalized.contains(" debug/")
        || normalized.contains(" log")
        || normalized.starts_with("none")
        || normalized.starts_with("cfcore")
}

fn is_warn_server_log(normalized: &str) -> bool {
    normalized.contains("[warning]")
        || normalized.contains(" w ")
        || normalized.contains(" warn/")
        || normalized.contains(" warning")
        || normalized.contains("warning:")
        || normalized.contains("couldn't")
        || normalized.contains("could not")
        || normalized.contains("failed")
        || normalized.contains("failure")
}

fn is_error_server_log(normalized: &str) -> bool {
    normalized.contains("[error]")
        || normalized.contains("[critical]")
        || normalized.contains(" error/")
        || normalized.contains(" error:")
        || normalized.contains(" error ")
        || normalized.starts_with("error")
        || normalized.contains(" fatal")
        || normalized.starts_with("fatal")
        || normalized.contains(" crash")
        || normalized.starts_with("crash")
        || normalized.contains("exception")
}

pub(crate) fn should_skip_duplicate_server_log(
    recent_lines: &mut RecentServerLogs,
    line: &str,
) -> bool {
    let now = SystemTime::now();

    while recent_lines.front().is_some_and(|(seen_at, _)| {
        now.duration_since(*seen_at)
            .map_or(true, |age| age > SERVER_LOG_DEDUPE_WINDOW)
    }) {
        recent_lines.pop_front();
    }

    if recent_lines.iter().any(|(_, seen_line)| seen_line == line) {
        return true;
    }

    while recent_lines.len() >= SERVER_LOG_DEDUPE_LIMIT {
        recent_lines.pop_front();
    }
    recent_lines.push_back((now, line.to_string()));
    false
}
