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
fn detects_genesis_part_one_from_flat_and_per_map_saves() {
    for save_folder in ["SavedArks", "SavedArks/Genesis_WP"] {
        let root = tempfile::tempdir().expect("创建服务端目录");
        let saves = root.path().join("ShooterGame/Saved").join(save_folder);
        fs::create_dir_all(&saves).expect("创建存档目录");
        fs::write(saves.join("Genesis_WP.ark"), []).expect("写入创世纪1存档");

        let (code, name) = infer_map_from_saved_arks(root.path()).expect("识别创世纪1存档");
        assert_eq!(code, "Genesis_WP");
        assert_eq!(name, "Genesis: Part 1");
    }
}
