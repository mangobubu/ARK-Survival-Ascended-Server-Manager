use crate::{
    ark_config_values::ini_bool,
    asa_config_metadata::{AsaConfigDefault, AsaConfigDefaultValue, AsaConfigTarget},
    instance_config_import_ini::{IniDocument, IniFile, PreservedIni, clean_ini_value},
    instance_config_import_mapping::parse_bool,
    models::ServerInstance,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, net::IpAddr, sync::LazyLock};

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
pub(crate) enum Section {
    ShooterGameMode,
    ServerSettings,
    SessionSettings,
    MultiHome,
    Ragnarok,
    MessageOfTheDay,
}

impl Section {
    fn name(self) -> &'static str {
        match self {
            Self::ShooterGameMode => "/Script/ShooterGame.ShooterGameMode",
            Self::ServerSettings => "ServerSettings",
            Self::SessionSettings => "SessionSettings",
            Self::MultiHome => "MultiHome",
            Self::Ragnarok => "Ragnarok",
            Self::MessageOfTheDay => "MessageOfTheDay",
        }
    }

    fn file(self) -> IniFile {
        if self == Self::ShooterGameMode {
            IniFile::Game
        } else {
            IniFile::User
        }
    }

    fn target(self) -> AsaConfigTarget {
        use AsaConfigTarget::*;
        match self {
            Self::ShooterGameMode => GameIniShooterGameMode,
            Self::ServerSettings => GameUserSettingsServerSettings,
            Self::SessionSettings => GameUserSettingsSessionSettings,
            Self::MultiHome => GameUserSettingsMultiHome,
            Self::Ragnarok => GameUserSettingsRagnarok,
            Self::MessageOfTheDay => GameUserSettingsMessageOfTheDay,
        }
    }

    fn custom_key(self) -> Option<&'static str> {
        let (section, key) = self.file().custom();
        (section == self.name()).then_some(key)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Booleans,
    Numbers,
    Texts,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum TextFormat {
    Ip,
    Time,
    Message,
}

#[derive(Deserialize)]
struct Definition<'a> {
    section: Section,
    ini: &'a str,
    #[serde(default, borrow)]
    maps: Vec<&'a str>,
    #[serde(default)]
    integer: bool,
    #[serde(default)]
    positive: bool,
    #[serde(default)]
    min: f64,
    format: Option<TextFormat>,
}

struct Field {
    metadata: AsaConfigDefault,
    kind: Kind,
    spec: Definition<'static>,
}

static FIELDS: LazyLock<Vec<Field>> = LazyLock::new(|| {
    let catalog: BTreeMap<Kind, BTreeMap<&str, Definition<'_>>> =
        serde_json::from_str(include_str!("../../../src/asaIniFields.json"))
            .expect("内置 ASA 配置字段目录格式错误");
    catalog
        .into_iter()
        .flat_map(|(kind, definitions)| {
            definitions.into_iter().map(move |(key, spec)| Field {
                metadata: AsaConfigDefault {
                    key,
                    value: AsaConfigDefaultValue::Inherited,
                    target: spec.section.target(),
                },
                kind,
                spec,
            })
        })
        .collect()
});

pub(crate) fn metadata_defaults() -> impl Iterator<Item = &'static AsaConfigDefault> {
    FIELDS.iter().map(|field| &field.metadata)
}

pub(crate) fn valid_batch_override(key: &str, value: &Value) -> bool {
    FIELDS.iter().any(|field| {
        field.metadata.key == key
            && field.spec.maps.is_empty()
            && matches!(
                field.spec.section,
                Section::ShooterGameMode | Section::ServerSettings | Section::MessageOfTheDay
            )
            && field.valid_value(value)
    })
}

impl Field {
    fn valid_number(&self, n: f64) -> bool {
        n.is_finite()
            && n >= self.spec.min
            && (!self.spec.positive || n > 0.0)
            && (!self.spec.integer || (n.fract() == 0.0 && n <= u32::MAX as f64))
    }

    fn valid_text(&self, text: &str) -> bool {
        if text.contains(['\r', '\n', '\0']) {
            return false;
        }
        if text.is_empty() {
            return true;
        }
        match self.spec.format {
            Some(TextFormat::Ip) => text.parse::<IpAddr>().is_ok(),
            Some(TextFormat::Time) => {
                let parts: Vec<_> = text.split(':').collect();
                (2..=3).contains(&parts.len())
                    && parts.iter().enumerate().all(|(i, part)| {
                        (1..=2).contains(&part.len())
                            && part.bytes().all(|c| c.is_ascii_digit())
                            && part
                                .parse::<u8>()
                                .is_ok_and(|n| n < if i == 0 { 24 } else { 60 })
                    })
            }
            _ => true,
        }
    }

    fn parse(&self, raw: &str) -> Option<Value> {
        let value = if self.kind == Kind::Texts
            && !matches!(self.spec.format, Some(TextFormat::Ip | TextFormat::Time))
        {
            raw
        } else {
            clean_ini_value(raw)
        };
        match self.kind {
            Kind::Booleans => parse_bool(value).map(Value::Bool),
            Kind::Numbers => value
                .parse::<f64>()
                .ok()
                .filter(|n| self.valid_number(*n))
                .map(|n| {
                    if self.spec.integer {
                        json!(n as u32)
                    } else {
                        json!(n)
                    }
                }),
            Kind::Texts => self
                .valid_text(value)
                .then(|| Value::String(value.to_owned())),
        }
    }

    fn valid_value(&self, value: &Value) -> bool {
        value.is_null()
            || match self.kind {
                Kind::Booleans => value.is_boolean(),
                Kind::Numbers => value.as_f64().is_some_and(|n| self.valid_number(n)),
                Kind::Texts => value.as_str().is_some_and(|s| self.valid_text(s)),
            }
    }

    fn matches_line(&self, line: &str) -> bool {
        line.split_once('=')
            .is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case(self.spec.ini))
    }

    fn custom_value(&self, text: &str) -> Option<Value> {
        let line = text.lines().rev().find(|line| self.matches_line(line))?;
        self.parse(line.split_once('=')?.1)
    }

    fn visible_on(&self, map_code: &str, map_name: &str) -> bool {
        self.spec.maps.is_empty()
            || self.spec.maps.iter().any(|m| {
                if *m == "Fjordur" {
                    map_name.trim().eq_ignore_ascii_case("Fjordur")
                        && !crate::server_maps::MAPS
                            .iter()
                            .any(|map| map.code.eq_ignore_ascii_case(map_code.trim()))
                } else {
                    m.eq_ignore_ascii_case(map_code.trim())
                }
            })
    }
}

pub(crate) fn append_overrides(lines: &mut Vec<String>, section: Section, config: &Value) {
    for field in FIELDS.iter().filter(|f| f.spec.section == section) {
        let value = match config.get(field.metadata.key) {
            Some(Value::Number(n)) => n.as_f64().expect("已校验数值").to_string(),
            Some(Value::Bool(b)) => ini_bool(*b).to_owned(),
            Some(Value::String(s)) => s.clone(),
            _ => continue,
        };
        lines.push(format!("{}={value}", field.spec.ini));
    }
}

pub(crate) fn append_optional_section(lines: &mut Vec<String>, section: Section, config: &Value) {
    let mut entries = Vec::new();
    append_overrides(&mut entries, section, config);
    if !entries.is_empty() {
        lines.push(String::new());
        lines.push(format!("[{}]", section.name()));
        lines.extend(entries);
    }
}

pub(crate) fn read_overrides(doc: &IniDocument, file: IniFile, config: &mut Map<String, Value>) {
    for field in FIELDS.iter().filter(|f| f.spec.section.file() == file) {
        let section = field.spec.section;
        doc.track_field(field.metadata.key);
        let custom = section
            .custom_key()
            .and(doc.custom.as_deref())
            .and_then(|text| field.custom_value(text));
        if let Some(value) = custom.or_else(|| {
            doc.peek(section.name(), field.spec.ini)
                .and_then(|v| field.parse(v))
        }) {
            doc.get(&[section.name()], field.spec.ini);
            config.insert(field.metadata.key.to_owned(), value);
        }
    }
}

pub(crate) fn fill_missing(
    file: IniFile,
    doc: &IniDocument,
    config: &mut Value,
    disk_instance: Option<&ServerInstance>,
) {
    let mut found = Map::new();
    read_overrides(doc, file, &mut found);
    for field in FIELDS.iter().filter(|f| f.spec.section.file() == file) {
        let key = field.metadata.key;
        if (config.get(key).is_none()
            || disk_instance.is_some_and(|i| !field.visible_on(&i.map_code, &i.map)))
            && let Some(v) = found.remove(key)
        {
            config[key] = v;
        }
    }
}

pub(crate) fn editable_config(dir: &std::path::Path, mut config: Value) -> Result<Value, String> {
    upgrade(&mut config)?;
    for file in [IniFile::Game, IniFile::User] {
        if FIELDS
            .iter()
            .any(|f| f.spec.section.file() == file && config.get(f.metadata.key).is_none())
            && let Some(text) =
                crate::instance_config_import_ini::read_text(&dir.join(file.name()))?
        {
            fill_missing(file, &IniDocument::parse(file, &text), &mut config, None);
        }
    }
    Ok(config)
}

pub(crate) fn cleared_keys(file: IniFile, config: &Value) -> Vec<(&'static str, &'static str)> {
    FIELDS
        .iter()
        .filter(|f| {
            f.spec.section.file() == file && config.get(f.metadata.key) == Some(&Value::Null)
        })
        .map(|f| (f.spec.section.name(), f.spec.ini))
        .collect()
}

/// 仅接管能够解析的原始赋值。缺省和显式清除分别由字段缺失和 null 表示。
pub(crate) fn upgrade(config: &mut Value) -> Result<PreservedIni, String> {
    crate::ark_config_values::discard_legacy_config_fields(config);
    if !config.is_object() {
        return Err("实例配置格式无效".to_owned());
    }
    let mut preserved: PreservedIni = serde_json::from_value(
        config
            .get("preservedIni")
            .cloned()
            .unwrap_or_else(|| json!({})),
    )
    .map_err(|e| format!("实例保留的 INI 数据无效：{e}"))?;
    for field in FIELDS.iter() {
        let section = field.spec.section;
        let file = section.file();
        let custom = section
            .custom_key()
            .and_then(|key| config.get(key))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let selected = config
            .get(field.metadata.key)
            .cloned()
            .or_else(|| field.custom_value(custom))
            .or_else(|| {
                preserved
                    .get(&file)?
                    .iter()
                    .filter(|s| s.section.eq_ignore_ascii_case(section.name()))
                    .flat_map(|s| &s.entries)
                    .rev()
                    .find(|e| e.key.eq_ignore_ascii_case(field.spec.ini))
                    .and_then(|e| field.parse(&e.value))
            });
        let Some(value) = selected else {
            continue;
        };
        if !field.valid_value(&value) {
            return Err(format!(
                "{} [{}] 中的 {} 取值无效",
                file.name(),
                section.name(),
                field.spec.ini
            ));
        }
        if let Some(custom_key) = section.custom_key()
            && custom.lines().any(|line| field.matches_line(line))
        {
            config[custom_key] = Value::String(
                custom
                    .lines()
                    .filter(|line| !field.matches_line(line))
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
        config[field.metadata.key] = value;
        if let Some(sections) = preserved.get_mut(&file) {
            sections.retain_mut(|s| {
                if !s.section.eq_ignore_ascii_case(section.name()) || s.entries.is_empty() {
                    return true;
                }
                s.entries
                    .retain(|e| !e.key.eq_ignore_ascii_case(field.spec.ini));
                !s.entries.is_empty()
            });
        }
    }
    if config.get("preservedIni").is_some() {
        preserved.retain(|_, sections| !sections.is_empty());
        config["preservedIni"] = json!(preserved);
    }
    Ok(preserved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 地图适用范围只匹配已选地图() {
        let cases: &[(&str, &str, &[&str])] = &[
            ("TheIsland_WP", "The Island", &[]),
            ("TheIsland_WP", "Fjordur", &[]),
            (
                "Ragnarok_WP",
                "Ragnarok",
                &[
                    "AllowMultipleTamedUnicorns",
                    "UnicornSpawnInterval",
                    "EnableVolcano",
                    "VolcanoInterval",
                    "VolcanoIntensity",
                ],
            ),
            ("Valguero_WP", "Valguero", &["ValgueroMemorialEntries"]),
            (
                "Extinction_WP",
                "Extinction",
                &["WorldBossKingKaijuSpawnTime"],
            ),
            (
                "LostColony_WP",
                "Lost Colony",
                &[
                    "OutpostAllowMaxStructuresNearby",
                    "CityOutpostAllowMaxStructuresNearby",
                    "OutpostSigilRewardMultiplier",
                ],
            ),
            (
                "Genesis_WP",
                "Genesis: Part 1",
                &[
                    "bDisableGenesisMissions",
                    "bGenesisUseStructuresPreventionVolumes",
                    "AllowTekSuitPowersInGenesis",
                    "MaxHexagonsPerCharacter",
                    "BaseHexagonRewardMultiplier",
                    "HexagonCostMultiplier",
                ],
            ),
            (
                "BobsMissions_WP",
                "Club ARK",
                &["BaseHexagonRewardMultiplier", "HexagonCostMultiplier"],
            ),
            (
                "CustomNorthernWorld_WP",
                "Fjordur",
                &["UseFjordurTraversalBuff"],
            ),
        ];
        for (code, name, expected) in cases {
            let mut actual: Vec<_> = FIELDS
                .iter()
                .filter(|f| !f.spec.maps.is_empty() && f.visible_on(code, name))
                .map(|f| f.spec.ini)
                .collect();
            let mut expected = expected.to_vec();
            actual.sort_unstable();
            expected.sort_unstable();
            assert_eq!(actual, expected, "{code} {name}");
        }
    }
}
