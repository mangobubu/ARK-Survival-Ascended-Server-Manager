use super::parser::normalize_server_version_value;
use std::{os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};

pub(super) fn read_ark_version(executable: &Path) -> Option<String> {
    let path: Vec<u16> = executable.as_os_str().encode_wide().chain([0]).collect();
    let size = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), ptr::null_mut()) };
    if size == 0 {
        return None;
    }
    // Win32 版本资源按 DWORD 对齐，只读取资源块即可取得游戏版本。
    let mut info = vec![0u32; (size as usize).div_ceil(4)];
    if unsafe { GetFileVersionInfoW(path.as_ptr(), 0, size, info.as_mut_ptr().cast()) } == 0 {
        return None;
    }

    // 资源内字段的地址和长度来自安装文件，限制在 Win32 已填充的缓冲区内。
    let words =
        unsafe { std::slice::from_raw_parts(info.as_ptr().cast::<u16>(), size as usize / 2) };
    let query = |key: &str| {
        let key: Vec<u16> = key.encode_utf16().chain([0]).collect();
        let mut value = ptr::null_mut();
        let mut len = 0;
        let ok =
            unsafe { VerQueryValueW(info.as_ptr().cast(), key.as_ptr(), &mut value, &mut len) };
        if ok == 0 {
            return None;
        }
        let offset = (value as usize).checked_sub(words.as_ptr() as usize)?;
        if !offset.is_multiple_of(2) {
            return None;
        }
        Some((words.get(offset / 2..)?, len as usize))
    };
    let (translations, bytes) = query(r"\VarFileInfo\Translation")?;
    // Translation 长度以字节计，每个条目是两个 WORD。字符串长度则以 UTF-16 字符计。
    let (languages, _) = translations.get(..bytes / 2)?.as_chunks::<2>();
    languages.iter().find_map(|[language, code_page]| {
        let key = format!(r"\StringFileInfo\{language:04x}{code_page:04x}\ArkVersion");
        let (value, chars) = query(&key)?;
        let text = String::from_utf16(value.get(..chars)?).ok()?;
        normalize_server_version_value(text.trim_end_matches('\0'))
    })
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "需要用 ASA_TEST_INSTALL_DIR 指定实际的 ASA 安装目录"]
    fn 从真实服务端程序读取游戏版本() {
        let root = std::path::PathBuf::from(std::env::var_os("ASA_TEST_INSTALL_DIR").unwrap());
        let exe = crate::ark_config::asa_server_executable(&root);
        let version = super::read_ark_version(&exe).expect("程序中应有 ArkVersion 资源");
        assert_eq!(
            crate::server_version::read_installed_server_version(&root),
            Some(version.clone())
        );
        println!("{} 的服务端版本为 {version}", exe.display());
    }
}
