use crate::{asa_server_api::ApiInstallation, steamcmd_process::open_matching_process};
use std::{
    io,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    os::windows::process::ExitStatusExt,
    path::Path,
    process::ExitStatus,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::{GetExitCodeProcess, GetProcessTimes, WaitForSingleObject},
    },
};

pub(super) fn creation_time(handle: RawHandle) -> io::Result<SystemTime> {
    const WINDOWS_TO_UNIX_TICKS: u64 = 116_444_736_000_000_000;
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    if unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    let unix = ticks
        .checked_sub(WINDOWS_TO_UNIX_TICKS)
        .ok_or_else(|| io::Error::other("Windows 进程创建时间无效"))?;
    Ok(UNIX_EPOCH
        + Duration::from_secs(unix / 10_000_000)
        + Duration::from_nanos((unix % 10_000_000) * 100))
}

pub(super) fn exit_status(handle: RawHandle) -> io::Result<Option<ExitStatus>> {
    match unsafe { WaitForSingleObject(handle, 0) } {
        WAIT_TIMEOUT => return Ok(None),
        WAIT_OBJECT_0 => {}
        _ => return Err(io::Error::last_os_error()),
    }
    let mut code = 0;
    if unsafe { GetExitCodeProcess(handle, &mut code) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Some(ExitStatus::from_raw(code)))
}

pub(super) fn working_set_bytes(handle: RawHandle) -> Option<u64> {
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..Default::default()
    };
    unsafe {
        if exit_status(handle).ok()?.is_some() {
            return None;
        }
        (K32GetProcessMemoryInfo(handle, &mut counters, size) != 0)
            .then_some(counters.WorkingSetSize as u64)
    }
}

pub(super) fn find_game_child(parent: u32, executable: &Path) -> Option<OwnedHandle> {
    let entries = candidate_pids(&[executable]).ok()?;
    entries.into_iter().find_map(|(pid, parent_pid)| {
        if parent_pid != parent {
            return None;
        }
        open_matching_process(pid, executable).ok().flatten()
    })
}

pub(super) fn candidate_pids(executables: &[&Path]) -> io::Result<Vec<(u32, u32)>> {
    let names: Vec<_> = executables
        .iter()
        .filter_map(|exe| exe.file_name()?.to_str())
        .collect();
    let mut candidates = Vec::new();
    unsafe {
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let snapshot = OwnedHandle::from_raw_handle(raw);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut available = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
        while available != 0 {
            let len = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if names
                .iter()
                .any(|expected| expected.eq_ignore_ascii_case(&name))
            {
                candidates.push((entry.th32ProcessID, entry.th32ParentProcessID));
            }
            available = Process32NextW(snapshot.as_raw_handle(), &mut entry);
        }
    }
    Ok(candidates)
}

pub(crate) fn recovered_working_set_bytes(pid: u32, server: &Path) -> Option<u64> {
    if let Some(game) = open_matching_process(pid, server).ok()? {
        return working_set_bytes(game.as_raw_handle());
    }
    // 恢复时按正在运行的加载器核对身份，磁盘上的 API 安装方式可能已变化。
    let launcher = ApiInstallation::ExeLoader.executable(server);
    let _loader = open_matching_process(pid, &launcher).ok()??;
    let game = find_game_child(pid, server)?;
    working_set_bytes(game.as_raw_handle())
}
