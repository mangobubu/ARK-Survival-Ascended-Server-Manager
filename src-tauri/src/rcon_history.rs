use crate::app_state::now_millis;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const PAGE_SIZE: usize = 256;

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
    let mut file = open_locked(dir)?;
    file.rewind()?;
    let length = file.metadata()?.len();
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    let header_len = reader.read_until(b'\n', &mut line)? as u64;
    let generation: String = serde_json::from_slice(&line)?;
    let cursor =
        cursor.filter(|c| c.generation == generation && (header_len..=length).contains(&c.offset));
    let mut offset = cursor.map_or(header_len, |c| c.offset);
    if offset != header_len {
        reader.seek(SeekFrom::Start(offset))?;
    }
    let mut entries = Vec::new();
    let mut has_more = false;
    let start = offset;
    while offset < length {
        line.clear();
        reader.read_until(b'\n', &mut line)?;
        if !line.ends_with(b"\n") {
            break;
        }
        entries.push(serde_json::from_slice(&line)?);
        offset += line.len() as u64;
        if entries.len() == PAGE_SIZE || offset - start >= 256 * 1024 {
            has_more = offset < length;
            break;
        }
    }
    Ok(Page {
        entries,
        cursor: Cursor { generation, offset },
        reset: cursor.is_none(),
        has_more,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
