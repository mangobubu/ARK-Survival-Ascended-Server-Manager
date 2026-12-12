use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

// 包目录可能长期积累不同版本，限制每类文件的缓存条目。淘汰后按文件戳重读。
const MAX_CACHE_FILES: usize = 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileStamp {
    pub size: u64,
    pub created: Option<SystemTime>,
    pub modified: SystemTime,
}

impl FileStamp {
    pub fn read(path: &Path) -> Option<Self> {
        let metadata = path.metadata().ok()?;
        Some(Self {
            size: metadata.len(),
            modified: metadata.modified().ok()?,
            created: metadata.created().ok(),
        })
    }
}

pub(crate) struct FileCache<T>(Mutex<HashMap<PathBuf, (FileStamp, T)>>);

impl<T> Default for FileCache<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T: Clone> FileCache<T> {
    pub fn invalidate_directory(&self, directory: &Path) {
        if let Ok(mut entries) = self.0.lock() {
            entries.retain(|path, _| !path.starts_with(directory));
        }
    }

    pub fn get_or_read(
        &self,
        path: &Path,
        stamp: FileStamp,
        read: impl FnOnce() -> Option<T>,
    ) -> Option<T> {
        if let Some((previous, value)) = self.0.lock().ok()?.get(path)
            && *previous == stamp
        {
            return Some(value.clone());
        }
        // 文件读取不占用缓存锁。读取失败可能只是更新程序暂时占用了文件。
        let value = read()?;
        let mut entries = self.0.lock().ok()?;
        if entries.len() >= MAX_CACHE_FILES && !entries.contains_key(path) {
            // 批量淘汰，避免每次插入都扫描整张表。缓存满时也不阻断版本查询。
            let mut discard = MAX_CACHE_FILES / 4;
            entries.retain(|_, _| {
                if discard == 0 {
                    return true;
                }
                discard -= 1;
                false
            });
        }
        entries.insert(path.to_owned(), (stamp, value.clone()));
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 长期切换路径时缓存有上限且现用路径可更新() {
        let stamp = FileStamp {
            size: 1,
            created: None,
            modified: SystemTime::UNIX_EPOCH,
        };
        let cache = FileCache::default();
        for i in 0..3 * MAX_CACHE_FILES {
            let path = PathBuf::from(format!("cache/{i}"));
            assert_eq!(cache.get_or_read(&path, stamp, || Some(i)), Some(i));
        }
        assert!(cache.0.lock().unwrap().len() <= MAX_CACHE_FILES);
        cache.invalidate_directory(Path::new("cache"));
        assert!(cache.0.lock().unwrap().is_empty());
    }

    #[test]
    fn 命中缓存时跳过读取且文件变化后允许重试() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("version.txt");
        let cache = FileCache::default();
        std::fs::write(&file, "1").unwrap();
        let stamp = FileStamp::read(&file).unwrap();
        assert_eq!(cache.get_or_read(&file, stamp, || Some(1)), Some(1));
        assert_eq!(
            cache.get_or_read(&file, stamp, || panic!("不应重读")),
            Some(1)
        );
        std::fs::write(&file, "12").unwrap();
        let changed = FileStamp::read(&file).unwrap();
        assert_eq!(cache.get_or_read(&file, changed, || None), None);
        assert_eq!(cache.get_or_read(&file, changed, || Some(12)), Some(12));
        cache.invalidate_directory(dir.path());
        assert_eq!(cache.get_or_read(&file, changed, || Some(34)), Some(34));
    }
}
