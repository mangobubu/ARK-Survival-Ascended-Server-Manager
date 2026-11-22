use crate::ark_config_values::{
    CUSTOM_INI_BEGIN_SUFFIX, CUSTOM_INI_END_SUFFIX, CUSTOM_INI_MARKER_PREFIX,
};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashSet},
    fs, io,
    path::Path,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
pub(crate) enum IniFile {
    #[serde(rename = "GameUserSettings.ini")]
    User,
    #[serde(rename = "Game.ini")]
    Game,
    #[serde(rename = "Engine.ini")]
    Engine,
}

impl IniFile {
    pub const ALL: [Self; 3] = [Self::User, Self::Game, Self::Engine];

    pub fn name(self) -> &'static str {
        match self {
            Self::User => "GameUserSettings.ini",
            Self::Game => "Game.ini",
            Self::Engine => "Engine.ini",
        }
    }

    pub fn custom(self) -> (&'static str, &'static str) {
        match self {
            Self::User => ("ServerSettings", "customServerSettings"),
            Self::Game => (
                "/Script/ShooterGame.ShooterGameMode",
                "customGameIniSettings",
            ),
            Self::Engine => (
                "/Script/OnlineSubsystemUtils.IpNetDriver",
                "customEngineIniSettings",
            ),
        }
    }

    fn client_section(self, section: &str) -> bool {
        self == Self::User
            && [
                "ScalabilityGroups",
                "/Script/ShooterGame.ShooterGameUserSettings",
                "/Script/Engine.GameUserSettings",
            ]
            .iter()
            .any(|s| s.eq_ignore_ascii_case(section))
    }

    fn client_key(self, section: &str, key: &str) -> bool {
        self.client_section(section)
            || (self == Self::User
                && section.eq_ignore_ascii_case("Startup")
                && [
                    "FrameGenerationMethod",
                    "FrameGenerationMultiplier",
                    "SuperResolutionSystem",
                    "FSRQualityMode",
                    "DLSSQualityMode",
                    "LowLatencyEnabled",
                ]
                .iter()
                .any(|s| s.eq_ignore_ascii_case(key)))
    }
}

pub(crate) type PreservedIni = BTreeMap<IniFile, Vec<IniSection>>;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct IniSection {
    pub section: String,
    pub entries: Vec<IniEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct IniEntry {
    pub key: String,
    pub value: String,
    /// 管理器自定义块的位置用于还原块内外重复赋值的原顺序。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub custom: bool,
}

impl IniEntry {
    fn parse(line: &str) -> Option<Self> {
        let line = line.trim_start();
        if line.starts_with([';', '#', '[']) {
            return None;
        }
        let (key, value) = line.split_once('=')?;
        let key = key.trim();
        (!key.is_empty()).then(|| Self {
            key: key.to_owned(),
            value: value.to_owned(),
            custom: false,
        })
    }
}

pub(crate) struct IniDocument {
    pub sections: Vec<IniSection>,
    pub custom: Option<String>,
    read: RefCell<HashSet<(String, String)>>,
    pub fields: RefCell<std::collections::BTreeSet<String>>,
}

impl IniDocument {
    pub fn parse(file: IniFile, text: &str) -> Self {
        let mut document = Self {
            sections: Vec::new(),
            custom: None,
            read: RefCell::default(),
            fields: RefCell::default(),
        };
        let mut section = IniSection {
            section: String::new(),
            entries: Vec::new(),
        };
        let (custom_section, custom_key) = file.custom();
        let begin = format!("{CUSTOM_INI_MARKER_PREFIX}{custom_key}{CUSTOM_INI_BEGIN_SUFFIX}");
        let end = format!("{CUSTOM_INI_MARKER_PREFIX}{custom_key}{CUSTOM_INI_END_SUFFIX}");
        let lines = text
            .trim_start_matches('\u{feff}')
            .lines()
            .collect::<Vec<_>>();
        let mut index = 0;
        while index < lines.len() {
            let line = lines[index];
            index += 1;
            let trimmed = line.trim();
            if let Some(name) = trimmed.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
                if !section.section.is_empty() || !section.entries.is_empty() {
                    document.sections.push(section);
                }
                section = IniSection {
                    section: name.trim().to_owned(),
                    entries: Vec::new(),
                };
            } else if trimmed == begin && section.section.eq_ignore_ascii_case(custom_section) {
                let block = &lines[index..];
                if let Some(len) = block
                    .iter()
                    .take_while(|line| !line.trim_start().starts_with('['))
                    .position(|line| line.trim() == end)
                {
                    let custom = document.custom.get_or_insert_with(String::new);
                    for line in &block[..len] {
                        if let Some(mut entry) = IniEntry::parse(line) {
                            if !custom.is_empty() {
                                custom.push('\n');
                            }
                            custom.push_str(line.trim());
                            entry.custom = true;
                            section.entries.push(entry);
                        }
                    }
                    index += len + 1;
                }
            } else if let Some(entry) = IniEntry::parse(line) {
                section.entries.push(entry);
            }
        }
        if !section.section.is_empty() || !section.entries.is_empty() {
            document.sections.push(section);
        }
        document
    }

    pub fn track_field(&self, key: &str) {
        self.fields.borrow_mut().insert(key.to_owned());
    }

    pub fn peek(&self, name: &str, key: &str) -> Option<&str> {
        self.sections
            .iter()
            .rev()
            .filter(|s| s.section.eq_ignore_ascii_case(name))
            .flat_map(|s| s.entries.iter().rev())
            .find(|e| !e.custom && e.key.eq_ignore_ascii_case(key))
            .map(|e| e.value.as_str())
    }

    pub fn get(&self, sections: &[&str], key: &str) -> Option<&str> {
        for name in sections {
            if let Some(value) = self.peek(name, key) {
                self.read
                    .borrow_mut()
                    .insert((name.to_ascii_lowercase(), key.to_ascii_lowercase()));
                return Some(clean_ini_value(value));
            }
        }
        None
    }

    pub fn has_array_operations(&self, sections: &[&str], key: &str) -> bool {
        self.sections
            .iter()
            .filter(|s| {
                sections
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&s.section))
            })
            .flat_map(|s| &s.entries)
            .any(|entry| {
                !entry.custom
                    && entry
                        .key
                        .strip_prefix(['+', '-', '.', '!'])
                        .is_some_and(|name| name.trim().eq_ignore_ascii_case(key))
            })
    }

    pub fn get_all(&self, sections: &[&str], key: &str) -> Vec<&str> {
        let mut values = Vec::new();
        for section in &self.sections {
            if sections
                .iter()
                .any(|s| section.section.eq_ignore_ascii_case(s))
            {
                self.read.borrow_mut().insert((
                    section.section.to_ascii_lowercase(),
                    key.to_ascii_lowercase(),
                ));
                values.extend(
                    section
                        .entries
                        .iter()
                        .filter(|e| !e.custom && e.key.eq_ignore_ascii_case(key))
                        .map(|e| clean_ini_value(&e.value)),
                );
            }
        }
        values
    }

    pub fn remaining(self, file: IniFile) -> Vec<IniSection> {
        let read = self.read.into_inner();
        self.sections
            .into_iter()
            .filter_map(|mut section| {
                if file.client_section(&section.section) {
                    return None;
                }
                let empty_header = section.entries.is_empty()
                    && !section.section.is_empty()
                    && !section.section.eq_ignore_ascii_case(file.custom().0);
                let name = section.section.to_ascii_lowercase();
                section.entries.retain(|e| {
                    let key = e.key.to_ascii_lowercase();
                    if file.client_key(&name, &key) {
                        return false;
                    }
                    if file == IniFile::User && name == "serversettings" {
                        if key == "difficultyoffset" {
                            return false;
                        }
                        if crate::ark_config_game_user_settings::is_map_setting(&key) {
                            return true;
                        }
                    }
                    !read.contains(&(name.clone(), key))
                });
                (empty_header || !section.entries.is_empty()).then_some(section)
            })
            .collect()
    }
}

pub(crate) fn restore_text(file: IniFile, sections: &[IniSection]) -> Result<String, String> {
    let mut lines = Vec::new();
    for section in sections {
        if section.section.contains(['\n', '\r', '\0']) {
            return Err(format!("{} 中的配置节名无效", file.name()));
        }
        if file.client_section(&section.section) {
            continue;
        }
        if !section.section.is_empty() || !lines.is_empty() {
            lines.push(format!("[{}]", section.section));
        }
        let (custom_section, custom_key) = file.custom();
        let marker = format!("{CUSTOM_INI_MARKER_PREFIX}{custom_key}");
        let mut inside_custom = false;
        for entry in &section.entries {
            if entry.key.trim().is_empty()
                || entry.key.trim_start().starts_with(['[', ';', '#'])
                || entry.key.contains(['=', '\n', '\r', '\0'])
                || entry.value.contains(['\n', '\r', '\0'])
            {
                return Err(format!("{} 中有无效的单行配置项", file.name()));
            }
            if file.client_key(&section.section, &entry.key) {
                continue;
            }
            let custom = entry.custom && section.section.eq_ignore_ascii_case(custom_section);
            if custom != inside_custom {
                let suffix = if custom {
                    CUSTOM_INI_BEGIN_SUFFIX
                } else {
                    CUSTOM_INI_END_SUFFIX
                };
                lines.push(format!("{marker}{suffix}"));
                inside_custom = custom;
            }
            lines.push(format!("{}={}", entry.key, entry.value));
        }
        if inside_custom {
            lines.push(format!("{marker}{CUSTOM_INI_END_SUFFIX}"));
        }
    }
    Ok(lines.join("\r\n"))
}

pub(crate) fn read_text(path: &Path) -> Result<Option<String>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(decode_config_bytes(&bytes))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("无法读取配置文件 {}：{e}", path.display())),
    }
}

fn decode_config_bytes(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let little = bytes[0] == 0xff;
        let units = bytes[2..]
            .chunks_exact(2)
            .map(|p| {
                if little {
                    u16::from_le_bytes([p[0], p[1]])
                } else {
                    u16::from_be_bytes([p[0], p[1]])
                }
            })
            .collect::<Vec<_>>();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes)).into_owned()
}

pub(crate) fn clean_ini_value(value: &str) -> &str {
    let value = value.trim();
    for quote in ['"', '\''] {
        if let Some(text) = value
            .strip_prefix(quote)
            .and_then(|v| v.strip_suffix(quote))
        {
            return text.trim();
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_utf16_le_ini() {
        let mut bytes = vec![0xff, 0xfe];
        for unit in "[ServerSettings]\r\nSessionName=中文名称\r\n".encode_utf16() {
            bytes.extend(unit.to_le_bytes())
        }
        let document = IniDocument::parse(IniFile::User, &decode_config_bytes(&bytes));
        assert_eq!(
            document.get(&["ServerSettings"], "SessionName"),
            Some("中文名称")
        );
    }
}
