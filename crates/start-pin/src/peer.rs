// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Who is on the other end of the pipe. Both halves check before trusting a byte: Arke checks
//! that the pipe's client is this session's explorer.exe, and the DLL checks that the pipe's
//! server is the Arke exe named in the registration. Image path, session and user must all
//! match; the pipe's ACL and the nonce are the other two locks, not a substitute.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::{Owned, PWSTR};

/// An open process handle, closed on drop.
struct Process(Owned<HANDLE>);

fn open_process(pid: u32) -> Option<Process> {
    // SAFETY: plain Win32 call; the handle it returns is owned by the wrapper.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    // SAFETY: OpenProcess returned a new handle that only this wrapper holds.
    Some(Process(unsafe { Owned::new(handle) }))
}

/// The image path of process `pid`.
#[must_use]
pub fn process_image(pid: u32) -> Option<PathBuf> {
    let process = open_process(pid)?;
    let mut buf = vec![0u16; 1024];
    loop {
        let mut len = u32::try_from(buf.len()).ok()?;
        // SAFETY: buf is writable for `len` characters; the handle has query access.
        let named = unsafe {
            QueryFullProcessImageNameW(
                *process.0,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &raw mut len,
            )
        };
        match named {
            Ok(()) => {
                buf.truncate(len as usize);
                return Some(PathBuf::from(String::from_utf16_lossy(&buf)));
            }
            // A longer path than the buffer: grow and ask again, up to Windows' own limit.
            Err(_) if buf.len() < 32_768 => buf.resize(buf.len() * 2, 0),
            Err(_) => return None,
        }
    }
}

/// This process's image path.
#[must_use]
pub fn own_image() -> Option<PathBuf> {
    // SAFETY: plain Win32 call, no pointers.
    process_image(unsafe { GetCurrentProcessId() })
}

/// `%SystemRoot%\explorer.exe`: the only host the DLL serves, and the only client Arke takes.
#[must_use]
pub fn explorer_image() -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("explorer.exe")
}

/// The session of process `pid`.
fn session_of(pid: u32) -> Option<u32> {
    let mut session = 0u32;
    // SAFETY: session is a valid out pointer.
    unsafe { ProcessIdToSessionId(pid, &raw mut session) }
        .ok()
        .map(|()| session)
}

/// The user SID of a token, as a string.
fn token_user_sid(token: HANDLE) -> Option<String> {
    let mut len = 0u32;
    // Ignored: without a buffer this call fails by design; it only reports the size needed.
    // SAFETY: the first call only asks for the required size.
    let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &raw mut len) };
    if len == 0 || len > 64 * 1024 {
        return None;
    }
    // u64 alignment so TOKEN_USER can be read in place.
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: buf holds at least len bytes, is suitably aligned and valid for the call.
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            len,
            &raw mut len,
        )
    }
    .ok()?;
    // SAFETY: on success buf starts with a TOKEN_USER whose pointers point into buf.
    let user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };
    let mut text = PWSTR::null();
    // SAFETY: user.User.Sid is a valid SID; text is a valid out pointer.
    unsafe { ConvertSidToStringSidW(user.User.Sid, &raw mut text) }.ok()?;
    // SAFETY: ConvertSidToStringSidW allocated the string for this function; freed on drop,
    // after it is copied below.
    let memory = unsafe { Owned::new(HLOCAL(text.0.cast())) };
    // SAFETY: text is a system-allocated NUL-terminated string.
    let sid = unsafe { text.to_string() }.ok();
    drop(memory);
    sid
}

/// The user SID of process `pid`.
fn user_sid_of(pid: u32) -> Option<String> {
    let process = open_process(pid)?;
    let mut token = HANDLE::default();
    // SAFETY: token is a valid out pointer; the process handle has query access.
    unsafe { OpenProcessToken(*process.0, TOKEN_QUERY, &raw mut token) }.ok()?;
    // SAFETY: OpenProcessToken returned a new handle that only this wrapper holds.
    let token = unsafe { Owned::new(token) };
    token_user_sid(*token)
}

/// This process's user SID.
#[must_use]
pub fn own_user_sid() -> Option<String> {
    let mut token = HANDLE::default();
    // SAFETY: a pseudo handle for this process, needing no closing.
    let process = unsafe { GetCurrentProcess() };
    // SAFETY: `process` is this process; token is a valid out pointer.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) }.ok()?;
    // SAFETY: OpenProcessToken returned a new handle that only this wrapper holds.
    let token = unsafe { Owned::new(token) };
    token_user_sid(*token)
}

/// Whether two paths name the same file, as far as spelling can tell: case and `/` aside.
/// (Both sides come from the system — a process image and a registered path — not from a
/// caller, so no canonicalisation is needed or wanted.)
#[must_use]
pub fn same_path(a: &Path, b: &Path) -> bool {
    let fold = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    fold(a) == fold(b)
}

/// Whether process `pid` is the peer both halves expect: its image is `expected_image`, it
/// runs in this process's session, and as this process's user. Every check must pass; a
/// process that can't be asked about fails.
#[must_use]
pub fn is_expected_peer(pid: u32, expected_image: &Path) -> bool {
    if pid == 0 {
        return false;
    }
    // SAFETY: plain Win32 call, no pointers.
    let me = unsafe { GetCurrentProcessId() };
    process_image(pid).is_some_and(|image| same_path(&image, expected_image))
        && session_of(pid).is_some_and(|session| Some(session) == session_of(me))
        && user_sid_of(pid).is_some_and(|sid| Some(sid) == own_user_sid())
}

/// Closes `handle` when it goes out of scope. For the pipe ends both halves hold.
pub struct OwnedHandle(pub HANDLE);

// SAFETY: a HANDLE is a kernel object reference; ReadFile, WriteFile and CancelIoEx on one
// handle may run on different threads.
unsafe impl Send for OwnedHandle {}
// SAFETY: as above.
unsafe impl Sync for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // Ignored: nothing to do if closing fails.
            // SAFETY: self.0 is a valid handle owned by this struct and not yet closed.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}
