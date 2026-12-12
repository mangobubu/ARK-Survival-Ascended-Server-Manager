use crate::app_state::now_millis;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const PAGE_SIZE: usize = 256;
const VIEW_ROWS: usize = 100;
const PAGE_BYTES: u64 = 256 * 1024;

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Direction {
    Latest,
    Before,
    After,
}

pub(crate) fn directory(data_dir: &Path, id: &str) -> PathBuf {
    data_dir
        .join("rcon-logs")
        .join(format!("{:x}", Sha256::digest(id.as_bytes())))
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Kind {
    System,
    Success,
    Command,
    Response,
    Game,
    Error,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Entry {
    timestamp: u64,
    kind: Kind,
    pub(crate) message: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Cursor {
    generation: String,
    offset: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Page {
    pub(crate) entries: Vec<Entry>,
    cursor: Cursor,
    before: Option<Cursor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    keep_previous: Option<usize>,
    reset: bool,
    has_more: bool,
}

// 首行是标识本次清空的 JSON 字符串，其余每行一条记录。管理器和独立采集进程
// 对同一个文件句柄加系统锁，清空、追加与读取一页均不会交错。
fn open_locked(dir: &Path) -> io::Result<File> {
    fs::create_dir_all(dir)?;
    let mut file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("history.jsonl"))?;
    file.lock()?;
    if file.metadata()?.len() == 0 {
        new_generation(&mut file)?;
    }
    Ok(file)
}

fn new_generation(file: &mut File) -> io::Result<()> {
    file.rewind()?;
    writeln!(file, "\"{:016x}\"", rand::random::<u64>())?;
    let end = file.stream_position()?;
    file.set_len(end)
}

// 写入进程若在一行中途退出，保留此前的完整行，再从断点追加。
fn append_position(file: &mut File) -> io::Result<u64> {
    let end = file.seek(SeekFrom::End(0))?;
    let mut pos = end;
    let mut buf = [0; 1024];
    while pos > 0 {
        let size = pos.min(buf.len() as u64) as usize;
        pos -= size as u64;
        file.seek(SeekFrom::Start(pos))?;
        file.read_exact(&mut buf[..size])?;
        if let Some(index) = buf[..size].iter().rposition(|&b| b == b'\n') {
            let offset = pos + index as u64 + 1;
            if offset != end {
                file.set_len(offset)?;
            }
            return file.seek(SeekFrom::Start(offset));
        }
    }
    new_generation(file)?;
    file.stream_position()
}

pub(crate) fn append<'a>(
    dir: &Path,
    kind: Kind,
    messages: impl IntoIterator<Item = &'a str>,
) -> io::Result<()> {
    let timestamp = now_millis();
    let mut bytes = Vec::new();
    for message in messages {
        serde_json::to_writer(
            &mut bytes,
            &Entry {
                timestamp,
                kind,
                message: message.into(),
            },
        )?;
        bytes.push(b'\n');
    }
    if bytes.is_empty() {
        return Ok(());
    }
    let mut file = open_locked(dir)?;
    let offset = append_position(&mut file)?;
    if let Err(error) = file.write_all(&bytes) {
        file.set_len(offset)?;
        return Err(error);
    }
    Ok(())
}

pub(crate) fn clear(dir: &Path) -> io::Result<()> {
    new_generation(&mut open_locked(dir)?)
}

pub(crate) fn page(dir: &Path, cursor: Option<&Cursor>) -> io::Result<Page> {
    read_page(dir, cursor, None)
}

// 从右往左按块找完整行，只解码需要显示的一页。崩溃留下的半行不推进游标。
fn previous_bounds(
    reader: &mut BufReader<File>,
    header: u64,
    end: u64,
) -> io::Result<(u64, u64, usize)> {
    let mut buffer = [0; 8192];
    let mut pos = end;
    let mut right = None;
    let mut left = header;
    let mut rows = 0;
    // 包含首行代次标识的换行符，作为最早一条记录的起点。
    while pos >= header {
        let size = (pos - header + 1).min(buffer.len() as u64) as usize;
        pos -= size as u64;
        reader.seek(SeekFrom::Start(pos))?;
        reader.read_exact(&mut buffer[..size])?;
        for index in (0..size).rev() {
            if buffer[index] != b'\n' {
                continue;
            }
            let boundary = pos + index as u64 + 1;
            let Some(stop) = right else {
                right = Some(boundary);
                left = boundary;
                continue;
            };
            if rows > 0 && stop - boundary > PAGE_BYTES {
                return Ok((left, stop, rows));
            }
            rows += 1;
            left = boundary;
            if rows == VIEW_ROWS {
                return Ok((left, stop, rows));
            }
        }
    }
    Ok((left, right.unwrap_or(header), rows))
}

pub(crate) fn read_page(
    dir: &Path,
    cursor: Option<&Cursor>,
    direction: Option<Direction>,
) -> io::Result<Page> {
    let mut file = open_locked(dir)?;
    file.rewind()?;
    let length = file.metadata()?.len();
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    let header_len = reader.read_until(b'\n', &mut line)? as u64;
    let generation: String = serde_json::from_slice(&line)?;
    let cursor =
        cursor.filter(|c| c.generation == generation && (header_len..=length).contains(&c.offset));
    let (view_start, end, rows) = match (direction, cursor) {
        (Some(_), None) => previous_bounds(&mut reader, header_len, length)?,
        (Some(Direction::Latest), Some(c)) if c.offset != length => {
            previous_bounds(&mut reader, header_len, length)?
        }
        (Some(Direction::Before), Some(c)) => previous_bounds(&mut reader, header_len, c.offset)?,
        _ => (cursor.map_or(header_len, |c| c.offset), length, 0),
    };
    // 最新页可能因字节上限不足 100 条。只发送新行，并明确旧页尾部还能保留几行。
    let overlap = cursor.filter(|c| {
        direction == Some(Direction::Latest) && rows > 0 && (view_start..=end).contains(&c.offset)
    });
    let mut offset = overlap.map_or(view_start, |c| c.offset);
    reader.seek(SeekFrom::Start(offset))?;
    let mut entries = Vec::new();
    let start = offset;
    let max_rows = if direction.is_some() {
        VIEW_ROWS
    } else {
        PAGE_SIZE
    };
    while offset < end {
        line.clear();
        reader.read_until(b'\n', &mut line)?;
        if !line.ends_with(b"\n") {
            break;
        }
        entries.push(serde_json::from_slice(&line)?);
        offset += line.len() as u64;
        if entries.len() == max_rows || offset - start >= PAGE_BYTES {
            break;
        }
    }
    let before = (view_start > header_len).then(|| Cursor {
        generation: generation.clone(),
        offset: view_start,
    });
    let has_more = offset < end && (offset - start >= PAGE_BYTES || entries.len() == max_rows);
    Ok(Page {
        keep_previous: overlap.map(|_| rows.saturating_sub(entries.len())),
        entries,
        cursor: Cursor { generation, offset },
        before,
        reset: cursor.is_none()
            || direction == Some(Direction::Latest) && rows > 0 && overlap.is_none(),
        has_more,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 从末页双向翻页并在清空后丢弃旧游标() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let messages: Vec<_> = (0..251)
            .map(|i| format!("记录{i} {}", "字".repeat(80)))
            .collect();
        append(path, Kind::Game, messages.iter().map(String::as_str)).unwrap();
        let latest = read_page(path, None, Some(Direction::Latest)).unwrap();
        assert_eq!(latest.entries.len(), 100);
        assert_eq!(latest.entries[0].message, messages[151]);
        let same = read_page(path, Some(&latest.cursor), Some(Direction::Latest)).unwrap();
        assert!(!same.reset && same.entries.is_empty());
        let middle = read_page(path, latest.before.as_ref(), Some(Direction::Before)).unwrap();
        assert_eq!(middle.entries[0].message, messages[51]);
        assert_eq!(middle.entries.last().unwrap().message, messages[150]);
        let first = read_page(path, middle.before.as_ref(), Some(Direction::Before)).unwrap();
        assert!(first.before.is_none());
        assert_eq!(first.entries.len(), 51);
        let next = read_page(path, Some(&first.cursor), Some(Direction::After)).unwrap();
        assert!(next.has_more);
        assert_eq!(next.cursor.offset, middle.cursor.offset);
        append(path, Kind::Game, ["新增"]).unwrap();
        let newer = read_page(path, Some(&latest.cursor), Some(Direction::Latest)).unwrap();
        assert_eq!(newer.entries.last().unwrap().message, "新增");
        assert_eq!(newer.entries.len(), 1);
        assert_eq!(newer.keep_previous, Some(99));
        assert!(!newer.reset);
        append(path, Kind::Game, std::iter::repeat_n("离线期间新增", 150)).unwrap();
        let missed = read_page(path, Some(&newer.cursor), Some(Direction::Latest)).unwrap();
        assert!(missed.reset);
        assert_eq!(missed.entries.len(), 100);
        assert!(missed.keep_previous.is_none());
        clear(path).unwrap();
        append(path, Kind::Game, ["清空以后"]).unwrap();
        let reset = read_page(path, latest.before.as_ref(), Some(Direction::Before)).unwrap();
        assert!(reset.reset && reset.before.is_none());
        assert_eq!(reset.entries[0].message, "清空以后");
    }

    #[test]
    fn 末页跳过半行并允许单条记录超过字节上限() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let empty = read_page(path, None, Some(Direction::Latest)).unwrap();
        assert!(empty.entries.is_empty());
        let large = "长".repeat(100_000);
        append(path, Kind::Response, ["之前", &large]).unwrap();
        File::options()
            .append(true)
            .open(path.join("history.jsonl"))
            .unwrap()
            .write_all(b"{")
            .unwrap();
        let last = read_page(path, None, Some(Direction::Latest)).unwrap();
        assert_eq!(last.entries.len(), 1);
        assert_eq!(last.entries[0].message, large);
        let previous = read_page(path, last.before.as_ref(), Some(Direction::Before)).unwrap();
        assert_eq!(previous.entries[0].message, "之前");
    }

    #[test]
    fn 历史跨窗口和重启完整续读且仅清空指定实例() {
        let temp = tempfile::tempdir().unwrap();
        let island = directory(temp.path(), "island");
        let other = directory(temp.path(), "../other");
        append(&other, Kind::Game, ["保留"]).unwrap();
        append(&island, Kind::Game, std::iter::repeat_n("玩家的操作", 1800)).unwrap();
        let mut loaded = page(&island, None).unwrap();
        let mut count = loaded.entries.len();
        while loaded.has_more {
            loaded = page(&island, Some(&loaded.cursor)).unwrap();
            assert!(!loaded.reset);
            count += loaded.entries.len();
        }
        assert_eq!(count, 1800);
        append(&island, Kind::Response, ["第一行\n第二行"]).unwrap();
        let next = page(&island, Some(&loaded.cursor)).unwrap();
        assert_eq!(next.entries[0].message, "第一行\n第二行");
        clear(&island).unwrap();
        append(&island, Kind::Command, ["ListPlayers"]).unwrap();
        let reset = page(&island, Some(&next.cursor)).unwrap();
        assert!(reset.reset);
        assert_eq!(reset.entries.len(), 1);
        assert_eq!(reset.entries[0].message, "ListPlayers");
        assert_eq!(page(&other, None).unwrap().entries[0].message, "保留");
    }

    #[test]
    fn 写入进程中断留下的半行不会破坏此前或后续记录() {
        let temp = tempfile::tempdir().unwrap();
        append(temp.path(), Kind::Game, ["之前"]).unwrap();
        let previous = page(temp.path(), None).unwrap();
        File::options()
            .append(true)
            .open(temp.path().join("history.jsonl"))
            .unwrap()
            .write_all(b"{\"message\":\"\xe5")
            .unwrap();
        assert!(
            page(temp.path(), Some(&previous.cursor))
                .unwrap()
                .entries
                .is_empty()
        );
        append(temp.path(), Kind::Game, ["之后"]).unwrap();
        let all = page(temp.path(), None).unwrap().entries;
        assert_eq!(
            all.iter().map(|e| e.message.as_str()).collect::<Vec<_>>(),
            ["之前", "之后"]
        );
    }
}
