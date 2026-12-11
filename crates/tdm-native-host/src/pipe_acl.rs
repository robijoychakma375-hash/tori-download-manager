//! Windows Named Pipe Access Control List (DACL) Hardening (Gate 38.8).
//!
//! Enforces an explicit, least-privilege Discretionary Access Control List (DACL)
//! on Windows Named Pipes, restricting pipe access strictly to:
//! 1. The Current User Security Identifier (SID) (`GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE`).
//! 2. NT AUTHORITY\SYSTEM (`GENERIC_ALL`).
//!
//! The DACL is created with `SE_DACL_PROTECTED` (`D:P` in SDDL) to prevent permissive
//! inheritance from parent containers, completely denying access to `Everyone`,
//! `Authenticated Users`, or other interactive users on the host.
//!
//! Also enforces `PIPE_REJECT_REMOTE_CLIENTS` (`0x00000008`) at creation time to ensure
//! network clients cannot connect over SMB/Named Pipe shares.

use std::io;

#[cfg(windows)]
use std::ffi::OsStr;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
#[cfg(windows)]
use std::os::windows::io::RawHandle;
#[cfg(windows)]
use tokio::net::windows::named_pipe::NamedPipeServer;

#[cfg(windows)]
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
mod win32 {
    use std::ffi::c_void;

    pub type HANDLE = *mut c_void;
    pub type BOOL = i32;
    pub type DWORD = u32;
    pub type LPCWSTR = *const u16;
    pub type LPWSTR = *mut u16;

    pub const TOKEN_QUERY: DWORD = 0x0008;
    pub const TOKEN_USER_CLASS: i32 = 1;
    pub const SDDL_REVISION_1: DWORD = 1;

    pub const PIPE_ACCESS_DUPLEX: DWORD = 0x00000003;
    pub const FILE_FLAG_FIRST_PIPE_INSTANCE: DWORD = 0x00080000;
    pub const FILE_FLAG_OVERLAPPED: DWORD = 0x40000000;

    pub const PIPE_TYPE_BYTE: DWORD = 0x00000000;
    pub const PIPE_READMODE_BYTE: DWORD = 0x00000000;
    pub const PIPE_WAIT: DWORD = 0x00000000;
    pub const PIPE_REJECT_REMOTE_CLIENTS: DWORD = 0x00000008;

    pub const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;

    #[repr(C)]
    pub struct SID_AND_ATTRIBUTES {
        pub sid: *mut c_void,
        pub attributes: DWORD,
    }

    #[repr(C)]
    pub struct TOKEN_USER {
        pub user: SID_AND_ATTRIBUTES,
    }

    #[repr(C)]
    pub struct SECURITY_ATTRIBUTES {
        pub n_length: DWORD,
        pub lp_security_descriptor: *mut c_void,
        pub b_inherit_handle: BOOL,
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetCurrentProcess() -> HANDLE;
        pub fn CloseHandle(h_object: HANDLE) -> BOOL;
        pub fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
        pub fn CreateNamedPipeW(
            lp_name: LPCWSTR,
            dw_open_mode: DWORD,
            dw_pipe_mode: DWORD,
            n_max_instances: DWORD,
            n_out_buffer_size: DWORD,
            n_in_buffer_size: DWORD,
            n_default_time_out: DWORD,
            lp_security_attributes: *const SECURITY_ATTRIBUTES,
        ) -> HANDLE;
    }

    #[link(name = "advapi32")]
    extern "system" {
        pub fn OpenProcessToken(
            process_handle: HANDLE,
            desired_access: DWORD,
            token_handle: *mut HANDLE,
        ) -> BOOL;
        pub fn GetTokenInformation(
            token_handle: HANDLE,
            token_information_class: i32,
            token_information: *mut c_void,
            token_information_length: DWORD,
            return_length: *mut DWORD,
        ) -> BOOL;
        pub fn ConvertSidToStringSidW(sid: *mut c_void, string_sid: *mut LPWSTR) -> BOOL;
        pub fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            string_security_descriptor: LPCWSTR,
            string_sd_revision: DWORD,
            security_descriptor: *mut *mut c_void,
            security_descriptor_size: *mut DWORD,
        ) -> BOOL;
    }
}

/// RAII wrapper for a Win32 Security Descriptor allocated by
/// `ConvertStringSecurityDescriptorToSecurityDescriptorW`.
#[cfg(windows)]
pub struct ScopedSecurityDescriptor {
    ptr: *mut std::ffi::c_void,
}

#[cfg(windows)]
impl ScopedSecurityDescriptor {
    pub fn as_ptr(&self) -> *mut std::ffi::c_void {
        self.ptr
    }
}

#[cfg(windows)]
impl Drop for ScopedSecurityDescriptor {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                win32::LocalFree(self.ptr);
            }
        }
    }
}

/// Resolves the current user's Windows Security Identifier (SID) as an SDDL string.
#[cfg(windows)]
pub fn get_current_user_sid() -> io::Result<String> {
    unsafe {
        let mut token: win32::HANDLE = std::ptr::null_mut();
        let res =
            win32::OpenProcessToken(win32::GetCurrentProcess(), win32::TOKEN_QUERY, &mut token);
        if res == 0 || token.is_null() {
            return Err(io::Error::last_os_error());
        }

        struct TokenCloser(win32::HANDLE);
        impl Drop for TokenCloser {
            fn drop(&mut self) {
                unsafe {
                    win32::CloseHandle(self.0);
                }
            }
        }
        let _closer = TokenCloser(token);

        let mut return_length: win32::DWORD = 0;
        let _ = win32::GetTokenInformation(
            token,
            win32::TOKEN_USER_CLASS,
            std::ptr::null_mut(),
            0,
            &mut return_length,
        );

        if return_length == 0 {
            return Err(io::Error::other(
                "Failed to retrieve TokenUser length from OpenProcessToken",
            ));
        }

        let mut buffer = vec![0u8; return_length as usize];
        let ok = win32::GetTokenInformation(
            token,
            win32::TOKEN_USER_CLASS,
            buffer.as_mut_ptr() as *mut std::ffi::c_void,
            return_length,
            &mut return_length,
        );
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }

        let token_user = &*(buffer.as_ptr() as *const win32::TOKEN_USER);
        let mut string_sid_ptr: win32::LPWSTR = std::ptr::null_mut();
        let conv_ok = win32::ConvertSidToStringSidW(token_user.user.sid, &mut string_sid_ptr);
        if conv_ok == 0 || string_sid_ptr.is_null() {
            return Err(io::Error::last_os_error());
        }

        struct SidStringCloser(win32::LPWSTR);
        impl Drop for SidStringCloser {
            fn drop(&mut self) {
                unsafe {
                    win32::LocalFree(self.0 as *mut std::ffi::c_void);
                }
            }
        }
        let _sid_closer = SidStringCloser(string_sid_ptr);

        let mut len = 0;
        while *string_sid_ptr.add(len) != 0 {
            len += 1;
        }
        let wide_slice = std::slice::from_raw_parts(string_sid_ptr, len);
        let sid_string = String::from_utf16_lossy(wide_slice);

        Ok(sid_string)
    }
}

/// Fallback for non-Windows platforms (testing/compilation only).
#[cfg(not(windows))]
pub fn get_current_user_sid() -> io::Result<String> {
    Ok("S-1-5-21-UNIX-MOCK-SID".to_string())
}

pub const PIPE_BUFFER_SIZE: u32 = 65536;
pub const PIPE_UNLIMITED_INSTANCES: u32 = 255;

/// Returns the user-scoped pipe name with current user SID encoded.
pub fn get_user_scoped_pipe_name(base: &str) -> String {
    let sid = get_current_user_sid().unwrap_or_else(|_| "unknown".to_string());
    let clean_sid = sid.replace('-', "_");
    format!(r"\\.\pipe\tori-{}-{}", clean_sid, base)
}

/// Returns the formatted SDDL string for the pipe security descriptor.
pub fn build_pipe_security_descriptor_sddl() -> io::Result<String> {
    let sid = get_current_user_sid()?;
    Ok(format!("D:P(A;;GA;;;SY)(A;;0x12019f;;;{})", sid))
}

/// Constructs a hardened Windows Security Descriptor restricting access to the current user SID and SYSTEM.
#[cfg(windows)]
pub fn build_pipe_security_descriptor() -> io::Result<ScopedSecurityDescriptor> {
    let sddl = build_pipe_security_descriptor_sddl()?;
    let wide_sddl: Vec<u16> = OsStr::new(&sddl)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut p_sd: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut sd_size: win32::DWORD = 0;

    let ok = unsafe {
        win32::ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide_sddl.as_ptr(),
            win32::SDDL_REVISION_1,
            &mut p_sd,
            &mut sd_size,
        )
    };

    if ok == 0 || p_sd.is_null() {
        return Err(io::Error::last_os_error());
    }

    Ok(ScopedSecurityDescriptor { ptr: p_sd })
}

/// Creates a new asynchronous Tokio `NamedPipeServer` instance protected by an explicit
/// Windows DACL authorizing ONLY the current user SID and SYSTEM, and rejecting remote network clients.
#[cfg(windows)]
pub fn create_secured_named_pipe_server(
    pipe_name: &str,
    first_instance: bool,
    max_instances: u32,
) -> io::Result<NamedPipeServer> {
    let sd = build_pipe_security_descriptor()?;

    let sa = win32::SECURITY_ATTRIBUTES {
        n_length: std::mem::size_of::<win32::SECURITY_ATTRIBUTES>() as win32::DWORD,
        lp_security_descriptor: sd.as_ptr(),
        b_inherit_handle: 0,
    };

    let wide_name: Vec<u16> = OsStr::new(pipe_name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut open_mode = win32::PIPE_ACCESS_DUPLEX | win32::FILE_FLAG_OVERLAPPED;
    if first_instance {
        open_mode |= win32::FILE_FLAG_FIRST_PIPE_INSTANCE;
    }

    let pipe_mode = win32::PIPE_TYPE_BYTE
        | win32::PIPE_READMODE_BYTE
        | win32::PIPE_WAIT
        | win32::PIPE_REJECT_REMOTE_CLIENTS;

    let handle = unsafe {
        win32::CreateNamedPipeW(
            wide_name.as_ptr(),
            open_mode,
            pipe_mode,
            max_instances.clamp(1, 255),
            65536,
            65536,
            0,
            &sa,
        )
    };

    if handle == win32::INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }

    let server = unsafe { NamedPipeServer::from_raw_handle(handle as RawHandle)? };
    Ok(server)
}

#[cfg(not(windows))]
pub fn build_pipe_security_descriptor() -> io::Result<()> {
    Ok(())
}
