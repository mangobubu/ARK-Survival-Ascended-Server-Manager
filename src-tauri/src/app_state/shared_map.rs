use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::value::{RawValue, to_raw_value};
use std::{
    collections::HashMap,
    ops::Deref,
    sync::{Arc, OnceLock},
};

// 日志提交时复用配置分区的 JSON；过大的分区直接序列化，避免常驻双份大配置。
const MAX_CACHED_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct SharedMap<T> {
    entries: Arc<HashMap<String, Arc<T>>>,
    encoded: Arc<OnceLock<Option<Box<RawValue>>>>,
}

impl<T> From<HashMap<String, Arc<T>>> for SharedMap<T> {
    fn from(entries: HashMap<String, Arc<T>>) -> Self {
        Self {
            entries: Arc::new(entries),
            encoded: Arc::default(),
        }
    }
}

impl<T> Default for SharedMap<T> {
    fn default() -> Self {
        HashMap::new().into()
    }
}

impl<T> Deref for SharedMap<T> {
    type Target = HashMap<String, Arc<T>>;

    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

impl<T> SharedMap<T> {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn insert(&mut self, key: String, value: Arc<T>) {
        self.encoded = Arc::default();
        Arc::make_mut(&mut self.entries).insert(key, value);
    }

    pub fn remove(&mut self, key: &str) {
        if self.entries.contains_key(key) {
            self.encoded = Arc::default();
            Arc::make_mut(&mut self.entries).remove(key);
        }
    }
}

impl<T: Serialize> Serialize for SharedMap<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let json = self.encoded.get_or_init(|| {
            to_raw_value(&self.entries)
                .ok()
                .filter(|raw| raw.get().len() <= MAX_CACHED_BYTES)
        });
        match json {
            Some(raw) => raw.serialize(serializer),
            None => self.entries.serialize(serializer),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for SharedMap<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        HashMap::deserialize(deserializer).map(Self::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn 增删改配置后快照和序列化缓存各自独立() {
        let mut original = SharedMap::default();
        original.insert("a".into(), Arc::new(json!({"name":"旧值"})));
        let json = serde_json::to_string(&original).unwrap();
        let mut changed = original.clone();
        assert!(Arc::ptr_eq(&changed.encoded, &original.encoded));
        changed.insert("a".into(), Arc::new(json!({"name":"新值"})));
        assert_eq!(serde_json::to_value(&changed).unwrap()["a"]["name"], "新值");
        changed.remove("a");
        assert_eq!(serde_json::to_string(&changed).unwrap(), "{}");
        assert_eq!(serde_json::to_string(&original).unwrap(), json);
        let restored: SharedMap<Value> = serde_json::from_str(&json).unwrap();
        assert_eq!(restored["a"]["name"], "旧值");
    }

    #[test]
    fn 超出缓存预算仍可完整保存() {
        let mut map = SharedMap::default();
        map.insert("a".into(), Arc::new("x".repeat(MAX_CACHED_BYTES)));
        let serialized = serde_json::to_vec(&map).unwrap();
        assert!(matches!(map.encoded.get(), Some(None)));
        let restored: HashMap<String, String> = serde_json::from_slice(&serialized).unwrap();
        assert_eq!(restored["a"].len(), MAX_CACHED_BYTES);
    }
}
