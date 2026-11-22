use crate::server_maps::{MAPS, ServerMap};
use std::{fs, path::Path, time::SystemTime};

pub(crate) fn infer_map_from_saved_arks(root: &Path) -> Option<(String, String)> {
    let save_dirs = [
        root.join("ShooterGame").join("Saved").join("SavedArks"),
        root.join("ShooterGame")
            .join("Saved")
            .join("SavedArksLocal"),
        root.join("Saved").join("SavedArks"),
        root.join("Saved").join("SavedArksLocal"),
    ];

    let mut directories = Vec::new();
    for root in save_dirs.into_iter().filter(|root| root.is_dir()) {
        directories.push(root.clone());
        directories.extend(MAPS.iter().map(|map| root.join(&map.code)));
    }

    let mut best_match: Option<(&ServerMap, SystemTime)> = None;
    for directory in directories {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(file_name) = path.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            let lower_name = file_name.to_ascii_lowercase();
            if !lower_name.ends_with(".ark") {
                continue;
            }
            let Some(map) = MAPS
                .iter()
                .find(|map| lower_name.starts_with(&map.code.to_ascii_lowercase()))
            else {
                continue;
            };
            let modified = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            if best_match.is_none_or(|(_, current)| modified > current) {
                best_match = Some((map, modified));
            }
        }
    }

    best_match.map(|(map, _)| (map.code.clone(), map.name.clone()))
}
