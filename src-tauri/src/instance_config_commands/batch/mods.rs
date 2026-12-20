use crate::{instance_config_commands::validate_mods, models::ModItem};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Change {
    Add {
        id: String,
        name: Option<String>,
        version: Option<String>,
        size: Option<String>,
    },
    Replace {
        id: String,
        new_id: String,
    },
    Enable {
        id: String,
    },
    Disable {
        id: String,
    },
    Remove {
        id: String,
    },
}

#[derive(Default)]
pub(super) struct Changes {
    additions: Vec<ModItem>,
    edits: HashMap<String, Change>,
}

fn new_mod(id: &str, enabled: bool) -> ModItem {
    ModItem {
        id: id.to_owned(),
        name: format!("MOD {id}"),
        version: "等待检测".into(),
        size: "未知大小".into(),
        enabled,
        update_available: None,
    }
}

impl Changes {
    pub(super) fn parse(value: Value) -> Result<Self, String> {
        let changes: Vec<Change> =
            serde_json::from_value(value).map_err(|e| format!("MOD 操作格式无效：{e}"))?;
        if changes.is_empty() {
            return Err("请至少选择一项 MOD 操作".into());
        }
        // 同一个 ID 只能参与一项操作，避免替换链或重复提交产生顺序依赖。
        let mut seen = HashSet::new();
        let mut check_id = |id: &str| {
            if id.is_empty() || id.starts_with('0') || !id.bytes().all(|c| c.is_ascii_digit()) {
                return Err(format!("CurseForge 项目 ID 必须是无前导零的正整数：{id}"));
            }
            if !seen.insert(id.to_owned()) {
                return Err(format!("MOD {id} 的操作重复或冲突"));
            }
            Ok(())
        };
        let mut result = Self::default();
        for change in changes {
            let id = match &change {
                Change::Replace { id, new_id } => {
                    check_id(new_id)?;
                    id
                }
                Change::Add { id, .. }
                | Change::Enable { id }
                | Change::Disable { id }
                | Change::Remove { id } => id,
            };
            check_id(id)?;
            if let Change::Add {
                id,
                name,
                version,
                size,
            } = change
            {
                let mut item = new_mod(&id, true);
                if let Some(name) = name {
                    item.name = name;
                }
                if let Some(version) = version {
                    item.version = version;
                }
                if let Some(size) = size {
                    item.size = size;
                }
                result.additions.push(item);
            } else {
                result.edits.insert(id.clone(), change);
            }
        }
        Ok(result)
    }

    pub(super) fn apply(&self, mods: &mut Vec<ModItem>) -> Result<usize, String> {
        // 历史导入的 ID 可能带前导零。仅按归一化 ID 匹配，保留未编辑项的原数据。
        let mut existing = HashSet::new();
        for item in mods.iter() {
            let id = item.id.trim_start_matches('0');
            if !existing.insert(id.to_owned()) {
                return Err(format!("加载列表内有重复的 MOD {id}，请先单独处理"));
            }
        }
        for (id, change) in &self.edits {
            if let Change::Replace { new_id, .. } = change
                && existing.contains(id)
                && existing.contains(new_id)
            {
                return Err(format!(
                    "无法将 MOD {id} 替换为 {new_id}，目标 ID 已在加载列表中"
                ));
            }
        }
        let mut changed = 0;
        mods.retain_mut(|item| {
            match self.edits.get(item.id.trim_start_matches('0')) {
                Some(Change::Remove { .. }) => {
                    changed += 1;
                    return false;
                }
                Some(Change::Replace { new_id, .. }) => *item = new_mod(new_id, item.enabled),
                Some(Change::Enable { .. }) if !item.enabled => item.enabled = true,
                Some(Change::Disable { .. }) if item.enabled => item.enabled = false,
                _ => return true,
            }
            changed += 1;
            true
        });
        for item in &self.additions {
            if !existing.contains(&item.id) {
                mods.push(item.clone());
                changed += 1;
            }
        }
        validate_mods(mods)?;
        Ok(changed)
    }
}
