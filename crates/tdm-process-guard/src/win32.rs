//! Windows kernel-handle pinned process identity verifier & shutdown controller.
//! Uses zero external crates so it stays auditable and small.

use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use crate::policy::{
    basename_lower, build_target_specs, evaluate_candidate, normalize_win_dos_path,
    CandidateDecision, CandidateSnapshot, FileIdentity, GuardExitCode, GuardMode, TargetSpec,
};

type Handle = *mut c_void;
type Hwnd = *mut c_void;

const INVALID_HANDLE: Handle = -1isize as Handle;
const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
const FILE_SHARE_ALL: u32 = 0x0000_0007;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const VOLUME_NAME_DOS: u32 = 0x0;

const PROCESS_TERMINATE: u32 = 0x0001;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const SYNCHRONIZE: u32 = 0x0010_0000;
const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_USER_CLASS: u32 = 1;
const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_BAD_LENGTH: u32 = 24;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

const WAIT_OBJECT_0: u32 = 0x0000_0000;
const WAIT_TIMEOUT: u32 = 0x0000_0102;
const WM_CLOSE: u32 = 0x0010;

#[repr(C)]
struct FileTime {
    dw_low_date_time: u32,
    dw_high_date_time: u32,
}

#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[repr(C)]
struct SidAndAttributes {
    sid: *mut c_void,
    attributes: u32,
}

#[repr(C)]
struct TokenUser {
    user: SidAndAttributes,
}

#[repr(C)]
struct ByHandleFileInformation {
    dw_file_attributes: u32,
    ft_creation_time: FileTime,
    ft_last_access_time: FileTime,
    ft_last_write_time: FileTime,
    dw_volume_serial_number: u32,
    n_file_size_high: u32,
    n_file_size_low: u32,
    n_number_of_links: u32,
    n_file_index_high: u32,
    n_file_index_low: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLastError() -> u32;
    fn CloseHandle(h_object: Handle) -> i32;
    fn GetCurrentProcess() -> Handle;
    fn GetCurrentProcessId() -> u32;
    fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> Handle;
    fn Process32FirstW(h_snapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(h_snapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
    fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> Handle;
    fn QueryFullProcessImageNameW(
        h_process: Handle,
        dw_flags: u32,
        lp_exe_name: *mut u16,
        lpdw_size: *mut u32,
    ) -> i32;
    fn GetProcessTimes(
        h_process: Handle,
        lp_creation_time: *mut FileTime,
        lp_exit_time: *mut FileTime,
        lp_kernel_time: *mut FileTime,
        lp_user_time: *mut FileTime,
    ) -> i32;
    fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: u32) -> u32;
    fn TerminateProcess(h_process: Handle, u_exit_code: u32) -> i32;
    fn GetFileAttributesW(lp_file_name: *const u16) -> u32;
    fn CreateFileW(
        lp_file_name: *const u16,
        dw_desired_access: u32,
        dw_share_mode: u32,
        lp_security_attributes: *mut c_void,
        dw_creation_disposition: u32,
        dw_flags_and_attributes: u32,
        h_template_file: Handle,
    ) -> Handle;
    fn GetFinalPathNameByHandleW(
        h_file: Handle,
        lpsz_file_path: *mut u16,
        cch_file_path: u32,
        dw_flags: u32,
    ) -> u32;
    fn GetFileInformationByHandle(
        h_file: Handle,
        lp_file_information: *mut ByHandleFileInformation,
    ) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(process_handle: Handle, desired_access: u32, token_handle: *mut Handle)
        -> i32;
    fn GetTokenInformation(
        token_handle: Handle,
        token_information_class: u32,
        token_information: *mut c_void,
        token_information_length: u32,
        return_length: *mut u32,
    ) -> i32;
    fn EqualSid(p_sid1: *mut c_void, p_sid2: *mut c_void) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(
        lp_enum_func: extern "system" fn(Hwnd, isize) -> i32,
        l_param: isize,
    ) -> i32;
    fn GetWindowThreadProcessId(h_wnd: Hwnd, lpdw_process_id: *mut u32) -> u32;
    fn IsWindowVisible(h_wnd: Hwnd) -> i32;
    fn GetClassNameW(h_wnd: Hwnd, lp_class_name: *mut u16, n_max_count: i32) -> i32;
    fn GetWindowTextW(h_wnd: Hwnd, lp_string: *mut u16, n_max_count: i32) -> i32;
    fn PostMessageW(h_wnd: Hwnd, msg: u32, w_param: usize, l_param: isize) -> i32;
}

/// Exclusive RAII owner for a Win32 kernel `HANDLE`. Takes ownership at most once via `from_raw`.
struct OwnedHandle(Handle);

impl OwnedHandle {
    fn from_raw(h: Handle) -> Option<Self> {
        if h.is_null() || h == INVALID_HANDLE {
            None
        } else {
            Some(Self(h))
        }
    }

    fn as_raw(&self) -> Handle {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn from_wide_slice(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    std::ffi::OsString::from_wide(&buf[..end])
        .to_string_lossy()
        .into_owned()
}

fn filetime_to_u64(ft: &FileTime) -> u64 {
    ((ft.dw_high_date_time as u64) << 32) | (ft.dw_low_date_time as u64)
}

fn check_reparse_components(path_str: &str) -> Result<bool, GuardExitCode> {
    let p = Path::new(path_str);
    let mut cur = std::path::PathBuf::new();
    for comp in p.components() {
        cur.push(comp);
        if matches!(comp, std::path::Component::Prefix(_) | std::path::Component::RootDir) {
            continue;
        }
        let wide = to_wide_null(&cur.to_string_lossy());
        let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
        if attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

fn canonicalize_existing_path_and_id(
    path_str: &str,
    is_dir: bool,
) -> Result<(String, Option<FileIdentity>, bool), u32> {
    if check_reparse_components(path_str).unwrap_or(true) {
        return Ok((path_str.to_string(), None, true));
    }
    let wide = to_wide_null(path_str);
    let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
    if attrs == INVALID_FILE_ATTRIBUTES {
        return Err(unsafe { GetLastError() });
    }
    let is_reparse = (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
    let flags = if is_dir { FILE_FLAG_BACKUP_SEMANTICS } else { 0 };
    let h = unsafe { CreateFileW(wide.as_ptr(), 0, FILE_SHARE_ALL, null_mut(), OPEN_EXISTING, flags, null_mut()) };
    let Some(handle) = OwnedHandle::from_raw(h) else {
        return Err(unsafe { GetLastError() });
    };

    let mut buf = vec![0u16; 1024];
    let mut len = unsafe { GetFinalPathNameByHandleW(handle.as_raw(), buf.as_mut_ptr(), buf.len() as u32, VOLUME_NAME_DOS) };
    if len == 0 {
        return Err(unsafe { GetLastError() });
    }
    if len as usize >= buf.len() {
        buf.resize(len as usize + 2, 0);
        len = unsafe { GetFinalPathNameByHandleW(handle.as_raw(), buf.as_mut_ptr(), buf.len() as u32, VOLUME_NAME_DOS) };
        if len == 0 {
            return Err(unsafe { GetLastError() });
        }
    }
    let final_raw = from_wide_slice(&buf[..len as usize]);

    let file_id = if is_dir {
        None
    } else {
        let mut info = std::mem::MaybeUninit::<ByHandleFileInformation>::zeroed();
        if unsafe { GetFileInformationByHandle(handle.as_raw(), info.as_mut_ptr()) } != 0 {
            let info = unsafe { info.assume_init() };
            Some(FileIdentity {
                volume_serial: info.dw_volume_serial_number,
                file_index_high: info.n_file_index_high,
                file_index_low: info.n_file_index_low,
            })
        } else {
            None
        }
    };

    Ok((final_raw, file_id, is_reparse))
}

fn read_process_token_user_buf(h_proc: Handle) -> Result<Vec<u8>, u32> {
    let mut raw_tok: Handle = null_mut();
    if unsafe { OpenProcessToken(h_proc, TOKEN_QUERY, &mut raw_tok) } == 0 {
        return Err(unsafe { GetLastError() });
    }
    let tok = OwnedHandle::from_raw(raw_tok).ok_or(ERROR_ACCESS_DENIED)?;
    let mut needed: u32 = 0;
    unsafe { GetTokenInformation(tok.as_raw(), TOKEN_USER_CLASS, null_mut(), 0, &mut needed) };
    let err = unsafe { GetLastError() };
    if err != ERROR_INSUFFICIENT_BUFFER || needed == 0 {
        return Err(err);
    }
    let mut buf = vec![0u8; needed as usize];
    if unsafe {
        GetTokenInformation(
            tok.as_raw(),
            TOKEN_USER_CLASS,
            buf.as_mut_ptr() as *mut c_void,
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(unsafe { GetLastError() });
    }
    Ok(buf)
}

fn sid_ptr_from_token_buf(buf: &[u8]) -> *mut c_void {
    unsafe { (*(buf.as_ptr() as *const TokenUser)).user.sid }
}

fn read_process_creation_time(h_proc: Handle) -> Option<u64> {
    let mut create = FileTime { dw_low_date_time: 0, dw_high_date_time: 0 };
    let mut exit = FileTime { dw_low_date_time: 0, dw_high_date_time: 0 };
    let mut kern = FileTime { dw_low_date_time: 0, dw_high_date_time: 0 };
    let mut user = FileTime { dw_low_date_time: 0, dw_high_date_time: 0 };
    if unsafe { GetProcessTimes(h_proc, &mut create, &mut exit, &mut kern, &mut user) } == 0 {
        None
    } else {
        Some(filetime_to_u64(&create))
    }
}

fn read_process_image_path(h_proc: Handle) -> Result<String, u32> {
    let mut buf = vec![0u16; 1024];
    loop {
        let mut size = buf.len() as u32;
        if unsafe { QueryFullProcessImageNameW(h_proc, 0, buf.as_mut_ptr(), &mut size) } != 0 {
            return Ok(from_wide_slice(&buf[..size as usize]));
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_INSUFFICIENT_BUFFER && buf.len() < 32768 {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        return Err(err);
    }
}

struct EnumWindowsCtx {
    target_pid: u32,
    main_hwnds: Vec<Hwnd>,
    other_hwnds: Vec<Hwnd>,
}

fn read_window_class(hwnd: Hwnd) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        String::new()
    } else {
        from_wide_slice(&buf[..len as usize])
    }
}

fn read_window_title(hwnd: Hwnd) -> String {
    let mut buf = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        String::new()
    } else {
        from_wide_slice(&buf[..len as usize])
    }
}

/// Filters out internal runtime/framework message targets so `WM_CLOSE` is sent only to
/// verified application windows (`Tauri Window` or visible non-internal windows with titles).
pub(crate) fn should_send_graceful_close(class_name: &str, title: &str, is_visible: bool) -> bool {
    let cls = class_name.trim().to_ascii_lowercase();
    if cls.is_empty()
        || cls == "tao thread event target"
        || cls == "tray_icon_app"
        || cls == "ime"
        || cls == "msctfime ui"
        || cls == "tooltips_class32"
        || cls.starts_with("chrome_widgetwin_")
        || cls.ends_with("-sic")
    {
        return false;
    }

    let trimmed_title = title.trim();
    if cls == "tauri window" {
        return is_visible || trimmed_title.eq_ignore_ascii_case("tori download manager");
    }

    is_visible && !trimmed_title.is_empty()
}

extern "system" fn collect_pid_hwnds(hwnd: Hwnd, lparam: isize) -> i32 {
    let ctx = unsafe { &mut *(lparam as *mut EnumWindowsCtx) };
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == ctx.target_pid {
        let is_visible = unsafe { IsWindowVisible(hwnd) } != 0;
        let cls = read_window_class(hwnd);
        let title = read_window_title(hwnd);
        if should_send_graceful_close(&cls, &title, is_visible) {
            if cls.trim().eq_ignore_ascii_case("tauri window")
                && title.trim().eq_ignore_ascii_case("tori download manager")
            {
                ctx.main_hwnds.push(hwnd);
            } else {
                ctx.other_hwnds.push(hwnd);
            }
        }
    }
    1
}

fn post_graceful_close(pid: u32) -> usize {
    let mut ctx = EnumWindowsCtx {
        target_pid: pid,
        main_hwnds: Vec::new(),
        other_hwnds: Vec::new(),
    };
    unsafe { EnumWindows(collect_pid_hwnds, (&mut ctx as *mut EnumWindowsCtx) as isize) };
    let targets = if !ctx.main_hwnds.is_empty() {
        &ctx.main_hwnds
    } else {
        &ctx.other_hwnds
    };
    for hwnd in targets {
        unsafe { PostMessageW(*hwnd, WM_CLOSE, 0, 0) };
    }
    targets.len()
}

fn snapshot_process_list() -> Result<Vec<(u32, u32, String)>, u32> {
    for _ in 0..3 {
        let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        let Some(snap) = OwnedHandle::from_raw(raw) else {
            let err = unsafe { GetLastError() };
            if err == ERROR_BAD_LENGTH {
                continue;
            }
            return Err(err);
        };

        let mut pe = ProcessEntry32W {
            dw_size: std::mem::size_of::<ProcessEntry32W>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0u16; 260],
        };
        let mut out = Vec::new();
        if unsafe { Process32FirstW(snap.as_raw(), &mut pe) } == 0 {
            return Ok(out);
        }
        loop {
            let name = from_wide_slice(&pe.sz_exe_file);
            out.push((pe.th32_process_id, pe.th32_parent_process_id, name));
            if unsafe { Process32NextW(snap.as_raw(), &mut pe) } == 0 {
                break;
            }
        }
        return Ok(out);
    }
    Err(ERROR_BAD_LENGTH)
}

pub struct RunOptions {
    pub install_dir: String,
    pub mode: GuardMode,
    pub upstream_guard_basenames: Vec<String>,
    pub graceful_ms: u64,
    pub allow_force_after_graceful: bool,
    pub verify_only: bool,
}

enum QueryHandleOutcome {
    Opened(OwnedHandle),
    Exited,
    Failed { access_denied: bool },
}

/// Opens exactly one owned query handle per process without wrapping raw handles twice.
fn open_query_handle(pid: u32) -> QueryHandleOutcome {
    let h_full = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, 0, pid) };
    if let Some(handle) = OwnedHandle::from_raw(h_full) {
        return QueryHandleOutcome::Opened(handle);
    }

    let err1 = unsafe { GetLastError() };
    if err1 == ERROR_INVALID_PARAMETER {
        return QueryHandleOutcome::Exited;
    }

    if err1 == ERROR_ACCESS_DENIED {
        // Retry query-only handle to inspect cross-user/foreign paths safely without SYNCHRONIZE.
        let h_limited = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if let Some(handle) = OwnedHandle::from_raw(h_limited) {
            return QueryHandleOutcome::Opened(handle);
        }
        let err2 = unsafe { GetLastError() };
        if err2 == ERROR_INVALID_PARAMETER {
            return QueryHandleOutcome::Exited;
        }
        return QueryHandleOutcome::Failed {
            access_denied: err1 == ERROR_ACCESS_DENIED || err2 == ERROR_ACCESS_DENIED,
        };
    }

    QueryHandleOutcome::Failed { access_denied: false }
}

pub fn execute_guard(opts: &RunOptions) -> GuardExitCode {
    let install_norm = match normalize_win_dos_path(&opts.install_dir) {
        Ok(p) => p,
        Err(msg) => {
            eprintln!("[tdm-process-guard] Unsafe install path rejected: {}", msg);
            return GuardExitCode::UnsafeInstallPath;
        }
    };

    if check_reparse_components(&install_norm).unwrap_or(true) {
        eprintln!("[tdm-process-guard] Install path contains a reparse point/junction; failing closed.");
        return GuardExitCode::UnsafeInstallPath;
    }

    let install_exists = Path::new(&install_norm).exists();
    let canonical_install_dir = if install_exists {
        match canonicalize_existing_path_and_id(&install_norm, true) {
            Ok((canon, _, false)) => match normalize_win_dos_path(&canon) {
                Ok(n) => n,
                Err(_) => return GuardExitCode::UnsafeInstallPath,
            },
            Ok((_, _, true)) => return GuardExitCode::UnsafeInstallPath,
            Err(_) => return GuardExitCode::UnsafeInstallPath,
        }
    } else {
        install_norm.clone()
    };

    let mut specs: Vec<TargetSpec> = match build_target_specs(&canonical_install_dir, opts.mode.expected_relative_targets()) {
        Ok(s) => s,
        Err(_) => return GuardExitCode::UnsafeInstallPath,
    };

    if install_exists {
        for spec in &mut specs {
            if check_reparse_components(&spec.canonical_path_lower).unwrap_or(true) {
                spec.disk_is_reparse = true;
                return GuardExitCode::UnsafeInstallPath;
            }
            if Path::new(&spec.canonical_path_lower).is_file() {
                match canonicalize_existing_path_and_id(&spec.canonical_path_lower, false) {
                    Ok((canon, fid, rep)) => {
                        if rep || normalize_win_dos_path(&canon).ok().as_deref() != Some(spec.canonical_path_lower.as_str()) {
                            return GuardExitCode::UnsafeInstallPath;
                        }
                        spec.disk_file_id = fid;
                    }
                    Err(_) => return GuardExitCode::UncertainIdentityOrAccessDenied,
                }
            }
        }
    }

    let self_pid = unsafe { GetCurrentProcessId() };
    let self_tok_buf = match read_process_token_user_buf(unsafe { GetCurrentProcess() }) {
        Ok(b) => b,
        Err(_) => return GuardExitCode::UncertainIdentityOrAccessDenied,
    };
    let self_sid = sid_ptr_from_token_buf(&self_tok_buf);

    let procs = match snapshot_process_list() {
        Ok(p) => p,
        Err(_) => return GuardExitCode::UncertainIdentityOrAccessDenied,
    };
    let self_parent_pid = procs.iter().find(|(p, _, _)| *p == self_pid).map(|(_, ppid, _)| *ppid).unwrap_or(0);

    let mut pinned_owned: Vec<(u32, String, OwnedHandle, u64)> = Vec::new();

    for (pid, _ppid, raw_name) in procs {
        if pid == 0 || pid == 4 || pid == self_pid || pid == self_parent_pid {
            continue;
        }
        let proc_base = basename_lower(&raw_name);
        let relevant = specs.iter().any(|s| s.basename_lower == proc_base)
            || opts.upstream_guard_basenames.iter().any(|b| b.eq_ignore_ascii_case(&proc_base));
        if !relevant {
            continue;
        }

        // 1) Pin a single owned query handle BEFORE inspecting identity to close TOCTOU window.
        let mut access_denied = false;
        let h_query = match open_query_handle(pid) {
            QueryHandleOutcome::Opened(handle) => handle,
            QueryHandleOutcome::Exited => continue, // NSIS-04: Process exited before handle open.
            QueryHandleOutcome::Failed {
                access_denied: denied,
            } => {
                let cand = CandidateSnapshot {
                    pid,
                    basename_lower: proc_base,
                    same_user_sid: None,
                    access_denied: denied,
                    exited_already: false,
                    creation_time_initial: None,
                    creation_time_reverified: None,
                    canonical_image_path: None,
                    image_file_id: None,
                    image_is_reparse: false,
                };
                let _ = evaluate_candidate(
                    &canonical_install_dir,
                    &specs,
                    &opts.upstream_guard_basenames,
                    &cand,
                );
                return GuardExitCode::UncertainIdentityOrAccessDenied;
            }
        };

        let creation_initial = read_process_creation_time(h_query.as_raw());
        let same_user_sid = match read_process_token_user_buf(h_query.as_raw()) {
            Ok(ref target_buf) => Some(unsafe { EqualSid(self_sid, sid_ptr_from_token_buf(target_buf)) } != 0),
            Err(ERROR_ACCESS_DENIED) => {
                access_denied = true;
                None
            }
            Err(_) => None,
        };

        let raw_image_path = match read_process_image_path(h_query.as_raw()) {
            Ok(p) => Some(p),
            Err(ERROR_ACCESS_DENIED) => {
                access_denied = true;
                None
            }
            Err(_) => None,
        };

        let mut canonical_image_path = None;
        let mut image_file_id = None;
        let mut image_is_reparse = false;
        if let Some(ref raw_img) = raw_image_path {
            if let Ok(norm_img) = normalize_win_dos_path(raw_img) {
                match canonicalize_existing_path_and_id(&norm_img, false) {
                    Ok((canon, fid, rep)) => {
                        canonical_image_path = Some(canon);
                        image_file_id = fid;
                        image_is_reparse = rep;
                    }
                    Err(_) => {
                        canonical_image_path = Some(norm_img);
                    }
                }
            } else {
                canonical_image_path = Some(raw_img.clone());
            }
        }

        // Open termination handle ONLY after identity verification passes on h_query,
        // while keeping h_query pinned so PID reuse between handles is detected.
        let pre_cand = CandidateSnapshot {
            pid,
            basename_lower: proc_base.clone(),
            same_user_sid,
            access_denied,
            exited_already: false,
            creation_time_initial: creation_initial,
            creation_time_reverified: creation_initial,
            canonical_image_path: canonical_image_path.clone(),
            image_file_id,
            image_is_reparse,
        };

        match evaluate_candidate(&canonical_install_dir, &specs, &opts.upstream_guard_basenames, &pre_cand) {
            CandidateDecision::IgnoreExistedOrNonTarget
            | CandidateDecision::IgnoreUnrelatedOutsideInstallDir
            | CandidateDecision::IgnoreOtherUserOutsideInstallDir => continue,
            CandidateDecision::FailClosedForeignUpstreamCollision => {
                eprintln!("[tdm-process-guard] Protected unrelated {} (PID {}) outside install dir; aborting to block unsafe upstream kill.", proc_base, pid);
                return GuardExitCode::ForeignUpstreamBasenameProtected;
            }
            CandidateDecision::FailClosedOtherUserInsideInstallDir => return GuardExitCode::CrossUserOwnedLock,
            CandidateDecision::FailClosedReparseOrUncPath => return GuardExitCode::UnsafeInstallPath,
            CandidateDecision::FailClosedPidReused | CandidateDecision::FailClosedAccessDeniedOrUncertain => {
                return GuardExitCode::UncertainIdentityOrAccessDenied;
            }
            CandidateDecision::TerminateVerifiedOwned { relative_path } => {
                if opts.verify_only {
                    println!("[VERIFY] Matched owned process PID={} path={}", pid, relative_path);
                    continue;
                }
                if !install_exists {
                    // Fail closed if install_dir itself doesn't exist yet
                    return GuardExitCode::UnsafeInstallPath;
                }
                let h_term_raw = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, 0, pid) };
                let Some(h_term) = OwnedHandle::from_raw(h_term_raw) else {
                    let err = unsafe { GetLastError() };
                    if err == ERROR_INVALID_PARAMETER {
                        continue;
                    }
                    return GuardExitCode::UncertainIdentityOrAccessDenied;
                };
                let creation_term = read_process_creation_time(h_term.as_raw());
                let path_term = read_process_image_path(h_term.as_raw()).ok().and_then(|p| normalize_win_dos_path(&p).ok());
                let path_query_norm = raw_image_path.as_deref().and_then(|p| normalize_win_dos_path(p).ok());
                if creation_term != creation_initial || path_term.is_none() || path_term != path_query_norm {
                    eprintln!("[tdm-process-guard] Detected PID reuse race on PID={}; failing closed.", pid);
                    return GuardExitCode::UncertainIdentityOrAccessDenied;
                }
                pinned_owned.push((pid, relative_path, h_term, creation_initial.unwrap_or(0)));
            }
        }
    }

    if opts.verify_only || pinned_owned.is_empty() {
        return GuardExitCode::Success;
    }

    // Graceful shutdown pass first using pinned handle + window close messages
    for (pid, rel, h_term, expected_ct) in &pinned_owned {
        if read_process_creation_time(h_term.as_raw()) != Some(*expected_ct) {
            return GuardExitCode::UncertainIdentityOrAccessDenied;
        }
        if unsafe { WaitForSingleObject(h_term.as_raw(), 0) } == WAIT_OBJECT_0 {
            continue;
        }
        let sent = post_graceful_close(*pid);
        eprintln!("[tdm-process-guard] Requested graceful close on owned {} (PID {}, windows={})", rel, pid, sent);
    }

    let deadline = Instant::now() + Duration::from_millis(opts.graceful_ms);
    for (pid, rel, h_term, expected_ct) in pinned_owned {
        let now = Instant::now();
        let wait_ms = if now < deadline {
            (deadline - now).as_millis().min(u32::MAX as u128) as u32
        } else {
            0
        };
        if unsafe { WaitForSingleObject(h_term.as_raw(), wait_ms) } == WAIT_OBJECT_0 {
            continue;
        }
        if !opts.allow_force_after_graceful {
            eprintln!("[tdm-process-guard] Owned {} (PID {}) remained active after graceful wait; failing closed.", rel, pid);
            return GuardExitCode::GracefulShutdownTimeout;
        }
        if read_process_creation_time(h_term.as_raw()) != Some(expected_ct) {
            return GuardExitCode::UncertainIdentityOrAccessDenied;
        }
        let w = unsafe { WaitForSingleObject(h_term.as_raw(), 0) };
        if w == WAIT_OBJECT_0 {
            continue;
        }
        if w != WAIT_TIMEOUT {
            return GuardExitCode::TerminateFailed;
        }
        if unsafe { TerminateProcess(h_term.as_raw(), 0) } == 0 {
            if unsafe { WaitForSingleObject(h_term.as_raw(), 200) } == WAIT_OBJECT_0 {
                continue;
            }
            return GuardExitCode::TerminateFailed;
        }
        if unsafe { WaitForSingleObject(h_term.as_raw(), 3000) } != WAIT_OBJECT_0 {
            return GuardExitCode::TerminateFailed;
        }
        eprintln!("[tdm-process-guard] Cleanly stopped verified owned {} (PID {}).", rel, pid);
    }

    GuardExitCode::Success
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::{Child, Command};
    use std::ptr::null;
    use std::sync::Mutex as StdMutex;
    use std::time::{SystemTime, UNIX_EPOCH};

    static PROCESS_TEST_MUTEX: StdMutex<()> = StdMutex::new(());

    const DUPLICATE_SAME_ACCESS: u32 = 0x0000_0002;
    const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
    const WS_VISIBLE: u32 = 0x1000_0000;
    const WM_DESTROY: u32 = 0x0002;
    const WM_QUIT: u32 = 0x0012;
    const CS_HREDRAW: u32 = 0x0002;
    const CS_VREDRAW: u32 = 0x0001;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt: Point,
    }

    #[repr(C)]
    struct WndClassW {
        style: u32,
        lpfn_wnd_proc: extern "system" fn(Hwnd, u32, usize, isize) -> isize,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: *mut c_void,
        h_icon: *mut c_void,
        h_cursor: *mut c_void,
        hbr_background: *mut c_void,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn DuplicateHandle(
            h_source_process_handle: Handle,
            h_source_handle: Handle,
            h_target_process_handle: Handle,
            lp_target_handle: *mut Handle,
            dw_desired_access: u32,
            b_inherit_handle: i32,
            dw_options: u32,
        ) -> i32;
        fn GetModuleHandleW(lp_module_name: *const u16) -> *mut c_void;
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(lp_wnd_class: *const WndClassW) -> u16;
        fn CreateWindowExW(
            dw_ex_style: u32,
            lp_class_name: *const u16,
            lp_window_name: *const u16,
            dw_style: u32,
            x: i32,
            y: i32,
            n_width: i32,
            n_height: i32,
            h_wnd_parent: Hwnd,
            h_menu: *mut c_void,
            h_instance: *mut c_void,
            lp_param: *mut c_void,
        ) -> Hwnd;
        fn DefWindowProcW(h_wnd: Hwnd, msg: u32, w_param: usize, l_param: isize) -> isize;
        fn DestroyWindow(h_wnd: Hwnd) -> i32;
        fn PostQuitMessage(n_exit_code: i32);
        fn GetMessageW(
            lp_msg: *mut Msg,
            h_wnd: Hwnd,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
        ) -> i32;
        fn TranslateMessage(lp_msg: *const Msg) -> i32;
        fn DispatchMessageW(lp_msg: *const Msg) -> isize;
    }

    extern "system" fn test_wnd_proc(hwnd: Hwnd, msg: u32, w_param: usize, l_param: isize) -> isize {
        match msg {
            WM_CLOSE => {
                unsafe { DestroyWindow(hwnd) };
                0
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) },
        }
    }

    struct TempTestDir(std::path::PathBuf);
    impl TempTestDir {
        fn new(label: &str) -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "tdm_guard_test_{}_{}_{}",
                label,
                unsafe { GetCurrentProcessId() },
                unique
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempTestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct ChildGuard(Option<Child>);
    impl ChildGuard {
        fn new(child: Child) -> Self {
            Self(Some(child))
        }
        fn id(&self) -> u32 {
            self.0.as_ref().unwrap().id()
        }
        fn is_running(&mut self) -> bool {
            matches!(self.0.as_mut().unwrap().try_wait(), Ok(None))
        }
    }
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            if let Some(mut c) = self.0.take() {
                if matches!(c.try_wait(), Ok(None)) {
                    let _ = c.kill();
                    let _ = c.wait();
                }
            }
        }
    }

    fn spawn_copied_child(exe_dest: &Path, mode: &str, ready_file: Option<&Path>) -> ChildGuard {
        if let Some(parent) = exe_dest.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let self_exe = std::env::current_exe().unwrap();
        fs::copy(&self_exe, exe_dest).unwrap();
        let mut cmd = Command::new(exe_dest);
        cmd.args(["--exact", "win32::tests::zz_guard_test_child_worker", "--nocapture"]);
        cmd.env("TDM_GUARD_TEST_MODE", mode);
        if let Some(rf) = ready_file {
            cmd.env("TDM_GUARD_TEST_READY_FILE", rf);
        }
        let child = cmd.spawn().unwrap();
        ChildGuard::new(child)
    }

    /// Inert helper during `cargo test`; acts as sleep/Win32-window target only when spawned with `TDM_GUARD_TEST_MODE`.
    #[test]
    fn zz_guard_test_child_worker() {
        let Ok(mode) = std::env::var("TDM_GUARD_TEST_MODE") else {
            return;
        };
        if mode == "sleep" {
            if let Ok(rf) = std::env::var("TDM_GUARD_TEST_READY_FILE") {
                let _ = fs::write(rf, b"ready");
            }
            std::thread::sleep(Duration::from_secs(20));
            return;
        }
        if mode == "window" {
            let class_name = to_wide_null("TdmGuardTestWindow");
            let title = to_wide_null("TORI Guard Test App Window");
            let h_inst = unsafe { GetModuleHandleW(null()) };
            let wc = WndClassW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfn_wnd_proc: test_wnd_proc,
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: h_inst,
                h_icon: null_mut(),
                h_cursor: null_mut(),
                hbr_background: null_mut(),
                lpsz_menu_name: null(),
                lpsz_class_name: class_name.as_ptr(),
            };
            unsafe { RegisterClassW(&wc) };
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    title.as_ptr(),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    -32000,
                    -32000,
                    120,
                    80,
                    null_mut(),
                    null_mut(),
                    h_inst,
                    null_mut(),
                )
            };
            assert!(!hwnd.is_null());
            if let Ok(rf) = std::env::var("TDM_GUARD_TEST_READY_FILE") {
                let _ = fs::write(rf, b"ready");
            }
            let mut msg = Msg {
                hwnd: null_mut(),
                message: 0,
                w_param: 0,
                l_param: 0,
                time: 0,
                pt: Point { x: 0, y: 0 },
            };
            unsafe {
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                    if msg.message == WM_QUIT {
                        break;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }

    #[test]
    fn test_owned_handle_invalid_and_real_lifetime() {
        assert!(OwnedHandle::from_raw(null_mut()).is_none());
        assert!(OwnedHandle::from_raw(INVALID_HANDLE).is_none());

        let self_proc = unsafe { GetCurrentProcess() };
        let mut dup: Handle = null_mut();
        let ok = unsafe {
            DuplicateHandle(
                self_proc,
                self_proc,
                self_proc,
                &mut dup,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            )
        };
        assert_ne!(ok, 0);
        let owned = OwnedHandle::from_raw(dup).expect("duplicated handle must wrap");
        assert!(read_process_creation_time(owned.as_raw()).is_some());
        drop(owned);

        assert!(matches!(open_query_handle(u32::MAX - 3), QueryHandleOutcome::Exited));
    }

    #[test]
    fn test_should_send_graceful_close_filters_internal_hwnds() {
        assert!(should_send_graceful_close("Tauri Window", "TORI Download Manager", true));
        assert!(should_send_graceful_close("Tauri Window", "TORI Download Manager", false));
        assert!(should_send_graceful_close("TdmGuardTestWindow", "Test Window", true));

        assert!(!should_send_graceful_close("Tao Thread Event Target", "", true));
        assert!(!should_send_graceful_close("tray_icon_app", "", false));
        assert!(!should_send_graceful_close("com.tori.downloadmanager-sic", "com.tori.downloadmanager-siw", true));
        assert!(!should_send_graceful_close("Chrome_WidgetWin_0", "Chrome Legacy Window", true));
        assert!(!should_send_graceful_close("IME", "Default IME", false));
        assert!(!should_send_graceful_close("MSCTFIME UI", "MSCTFIME UI", false));
        assert!(!should_send_graceful_close("CustomClass", "", true));
    }

    #[test]
    fn test_verify_only_no_match_and_unrelated_same_name_process() {
        let _serial = PROCESS_TEST_MUTEX.lock().unwrap();
        let tmp = TempTestDir::new("verify");
        let empty_install = tmp.path().join("install");
        fs::create_dir_all(&empty_install).unwrap();
        let foreign_exe = tmp.path().join("foreign").join("tdm-cli.exe");
        let ready = tmp.path().join("foreign_ready.flag");
        let mut foreign = spawn_copied_child(&foreign_exe, "sleep", Some(&ready));
        for _ in 0..100 {
            if ready.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(ready.exists());
        assert!(foreign.is_running());

        let code_ok = execute_guard(&RunOptions {
            install_dir: empty_install.to_string_lossy().into_owned(),
            mode: GuardMode::PreInstall,
            upstream_guard_basenames: Vec::new(),
            graceful_ms: 500,
            allow_force_after_graceful: false,
            verify_only: true,
        });
        assert_eq!(code_ok, GuardExitCode::Success);
        assert!(foreign.is_running(), "verify-only must never stop processes");

        let code_protected = execute_guard(&RunOptions {
            install_dir: empty_install.to_string_lossy().into_owned(),
            mode: GuardMode::PreInstall,
            upstream_guard_basenames: vec!["tdm-cli.exe".to_string()],
            graceful_ms: 500,
            allow_force_after_graceful: false,
            verify_only: true,
        });
        assert_eq!(code_protected, GuardExitCode::ForeignUpstreamBasenameProtected);
        assert!(foreign.is_running());
    }

    #[test]
    fn test_matching_process_stopped_and_unrelated_preserved() {
        let _serial = PROCESS_TEST_MUTEX.lock().unwrap();
        let tmp = TempTestDir::new("match");
        let install_dir = tmp.path().join("install");
        let owned_exe = install_dir.join("bin").join("tdm-cli.exe");
        let foreign_exe = tmp.path().join("foreign").join("tdm-cli.exe");
        let r1 = tmp.path().join("owned.ready");
        let r2 = tmp.path().join("foreign.ready");

        let mut owned = spawn_copied_child(&owned_exe, "sleep", Some(&r1));
        let mut foreign = spawn_copied_child(&foreign_exe, "sleep", Some(&r2));
        for _ in 0..100 {
            if r1.exists() && r2.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(r1.exists() && r2.exists());

        // 1) verify-only against install_dir confirms identity without terminating
        let v_code = execute_guard(&RunOptions {
            install_dir: install_dir.to_string_lossy().into_owned(),
            mode: GuardMode::PreInstall,
            upstream_guard_basenames: Vec::new(),
            graceful_ms: 500,
            allow_force_after_graceful: true,
            verify_only: true,
        });
        assert_eq!(v_code, GuardExitCode::Success);
        assert!(owned.is_running());
        assert!(foreign.is_running());

        // 2) enforce stops ONLY owned process and preserves unrelated same-name process
        let e_code = execute_guard(&RunOptions {
            install_dir: install_dir.to_string_lossy().into_owned(),
            mode: GuardMode::PreInstall,
            upstream_guard_basenames: Vec::new(),
            graceful_ms: 200,
            allow_force_after_graceful: true,
            verify_only: false,
        });
        assert_eq!(e_code, GuardExitCode::Success);
        assert!(!owned.is_running(), "owned target process should be stopped");
        assert!(foreign.is_running(), "unrelated same-name process must stay untouched");
        let _ = owned.id();
    }

    #[test]
    fn test_graceful_wm_close_shutdown_without_force() {
        let _serial = PROCESS_TEST_MUTEX.lock().unwrap();
        let tmp = TempTestDir::new("graceful");
        let install_dir = tmp.path().join("install");
        let owned_exe = install_dir.join("bin").join("tdm-cli.exe");
        let ready = tmp.path().join("win.ready");
        let mut owned = spawn_copied_child(&owned_exe, "window", Some(&ready));
        for _ in 0..100 {
            if ready.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(ready.exists());

        let code = execute_guard(&RunOptions {
            install_dir: install_dir.to_string_lossy().into_owned(),
            mode: GuardMode::PreInstall,
            upstream_guard_basenames: Vec::new(),
            graceful_ms: 5000,
            allow_force_after_graceful: false,
            verify_only: false,
        });
        assert_eq!(code, GuardExitCode::Success);
        assert!(!owned.is_running(), "graceful WM_CLOSE must close verified window cleanly without force kill");
    }
}
