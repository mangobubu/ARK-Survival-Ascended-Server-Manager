use super::infer_map_from_saved_arks;
use super::path_text::clean_windows_path_text;
use std::fs;

#[test]
fn hides_windows_verbatim_prefix_from_preview_paths() {
    assert_eq!(
        clean_windows_path_text(r"\\?\D:\Game\ASA-SERVER\ASA-01"),
        r"D:\Game\ASA-SERVER\ASA-01"
    );
    assert_eq!(
        clean_windows_path_text(r"\\?\UNC\server\share\ASA-01"),
        r"\\server\share\ASA-01"
    );
}

#[test]
fn detects_official_maps_from_flat_and_per_map_saves() {
    for (map, name) in [
        ("Genesis_WP", "Genesis: Part 1"),
        ("Dragontopia_WP", "Dragontopia"),
    ] {
        for save_folder in ["SavedArks".to_owned(), format!("SavedArks/{map}")] {
            let root = tempfile::tempdir().expect("创建服务端目录");
            let saves = root.path().join("ShooterGame/Saved").join(save_folder);
            fs::create_dir_all(&saves).expect("创建存档目录");
            fs::write(saves.join(format!("{map}.ark")), []).expect("写入地图存档");

            let detected = infer_map_from_saved_arks(root.path()).expect("识别官方地图存档");
            assert_eq!(detected, (map.to_owned(), name.to_owned()));
        }
    }
}
