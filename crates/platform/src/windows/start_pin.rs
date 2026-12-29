// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! "Pin to Start" from Arke: the client half of the bridge whose DLL half is
//! `crates/start-pin` (see its `protocol` for the whole exchange).
//!
//! Windows' native Start-pin handler only answers explorer.exe, so Arke asks Explorer's own
//! shell dispatch to run Arke's verb on a throwaway `.arke-start-pin` file; that loads the
//! bridge DLL into Explorer, which connects back to the named pipe created here and does the
//! pin from inside. Registration (HKCU only, `arke_core::start_pin`) happens ahead of need:
//! at startup (and when the setting is turned on) the embedded DLL is extracted to
//! `%LOCALAPPDATA%\Arke\start-pin\<hash>\` and the keys written, after checking nobody else
//! holds them, so the first click only triggers. A click still registers on the spot when
//! that hasn't happened (a portable copy, a failed startup registration). Nothing is triggered until the registration is
//! verified current, so a broken setup can never put an "open with" dialog in front of the
//! user. Blocking; call from a background thread. The whole exchange has a 15 s deadline.

use std::os::windows::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use arke_core::start_pin as registration;
use arke_core::wide;
use arke_start_pin::peer;
use arke_start_pin::protocol::{self, Request};
use sha2::{Digest, Sha256};
use windows::Win32::Foundation::{
    ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HLOCAL, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateGuid,
    CoCreateInstance, CoInitializeEx, CoUninitialize, IDispatch, IServiceProvider,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, INFINITE, IsWow64Process2, ResetEvent, WaitForSingleObject,
};
use windows::Win32::System::Variant::{VARIANT, VT_BSTR, VT_I4, VariantClear};
use windows::Win32::UI::Shell::{
    IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows, SHCNE_ASSOCCHANGED,
    SHCNF_IDLIST, SHChangeNotify, SID_STopLevelBrowser, SVGIO_BACKGROUND, SWC_DESKTOP,
    SWFO_NEEDDISPATCH, ShellWindows,
};
use windows::core::{BSTR, Interface, Owned, PCWSTR};

use super::registry::UserRegistry;

/// How a pin failed, in the three shapes the menu's toast tells apart. The detail (with the
/// `HRESULT`) goes to the log, never into the toast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// The bridge couldn't be set up: extracting the DLL, registering it, or a peer that
    /// wasn't who it had to be.
    Registration,
    /// Explorer didn't answer in time.
    Timeout,
    /// Windows won't pin this object (the native handler offered neither verb, or refused).
    Unsupported,
}

/// A failed pin: its kind, the stage it failed at, the full detail for the log, and the
/// `HRESULT` the CLI exits with. The stage and `HRESULT` also go into the toast as a short
/// code ([`Failure::code`]), so a screenshot of a failure names the exact link in the chain
/// that broke — the first real-PC failure could only be told as "registration", which
/// covers everything from extracting the DLL to Explorer refusing the verb.
#[derive(Clone, Debug)]
pub struct Failure {
    /// Which of the three shapes it was.
    pub kind: FailureKind,
    /// The stage that failed (`"TRIGGER"`, `"COM"`, `"PIPE"`, ...), for [`Failure::code`].
    pub stage: &'static str,
    /// What exactly failed, for the log.
    pub detail: String,
    /// The `HRESULT` behind it.
    pub hresult: i32,
}

impl Failure {
    /// The short diagnostic code for the toast: kind, stage and `HRESULT`, e.g.
    /// `REG-TRIGGER-0x80070483`. No paths, nothing private.
    #[must_use]
    pub fn code(&self) -> String {
        let kind = match self.kind {
            FailureKind::Registration => "REG",
            FailureKind::Timeout => "TIMEOUT",
            FailureKind::Unsupported => "UNSUPPORTED",
        };
        format!(
            "{kind}-{}-{:#010x}",
            self.stage,
            self.hresult.cast_unsigned()
        )
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} [{}]", self.detail, self.code())
    }
}

impl std::error::Error for Failure {}

impl Failure {
    fn registration(detail: String) -> Self {
        Self::at("SETUP", detail)
    }

    /// A registration-shaped failure at a named stage, keeping the real `HRESULT` when
    /// there is one instead of flattening everything to `E_ACCESSDENIED`.
    fn at(stage: &'static str, detail: String) -> Self {
        Self {
            kind: FailureKind::Registration,
            stage,
            detail,
            hresult: 0x8007_0005_u32.cast_signed(), // E_ACCESSDENIED
        }
    }

    fn at_hresult(stage: &'static str, detail: String, hresult: i32) -> Self {
        Self {
            kind: FailureKind::Registration,
            stage,
            detail,
            hresult,
        }
    }

    fn timeout(detail: String) -> Self {
        Self::timeout_at("WAIT", detail)
    }

    fn timeout_at(stage: &'static str, detail: String) -> Self {
        Self {
            kind: FailureKind::Timeout,
            stage,
            detail,
            hresult: 0x8007_05B4_u32.cast_signed(), // HRESULT_FROM_WIN32(ERROR_TIMEOUT)
        }
    }

    fn unsupported(detail: String, hresult: i32) -> Self {
        Self {
            kind: FailureKind::Unsupported,
            stage: "NATIVE",
            detail,
            hresult,
        }
    }
}

/// The whole exchange's deadline: the DLL polls up to 10 s for the state to flip, and the
/// rest is Explorer starting the verb.
const DEADLINE: Duration = Duration::from_secs(15);

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

/// `%LOCALAPPDATA%\Arke\start-pin`: where extracted DLLs live, one folder per content hash.
fn dll_root() -> Option<PathBuf> {
    env_dir("LOCALAPPDATA").map(|local| local.join("Arke").join("start-pin"))
}

/// The backup of what registration replaced (`%APPDATA%\Arke\start-pin-backup.json`).
fn backup_store() -> Result<registration::FileBackup, Failure> {
    env_dir("APPDATA")
        .map(|appdata| {
            registration::FileBackup(appdata.join("Arke").join(registration::BACKUP_FILE))
        })
        .ok_or_else(|| Failure::at("BACKUP", "APPDATA is not set".into()))
}

fn hash_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Where the DLL with these bytes belongs: a folder named by its content hash, so a new
/// version never overwrites a DLL Explorer may still have loaded.
fn dll_path_for(dll: &[u8]) -> Result<PathBuf, Failure> {
    dll_root()
        .map(|root| root.join(hash_hex(dll)).join(protocol::DLL_FILE_NAME))
        .ok_or_else(|| Failure::at("EXTRACT", "LOCALAPPDATA is not set".into()))
}

/// Puts the DLL at `path` if it isn't there already, and checks what is there is byte for
/// byte the embedded one. Written to a temporary name and renamed into place; an existing
/// file with other bytes is an error, never overwritten in place.
fn extract_dll(path: &Path, dll: &[u8]) -> Result<(), Failure> {
    let wanted = hash_hex(dll);
    if let Ok(existing) = std::fs::read(path) {
        return if hash_hex(&existing) == wanted {
            Ok(())
        } else {
            Err(Failure::registration(format!(
                "{} is not the DLL this Arke carries; not overwriting it",
                path.display()
            )))
        };
    }
    let dir = path
        .parent()
        .ok_or_else(|| Failure::registration("the DLL path has no folder".into()))?;
    std::fs::create_dir_all(dir)
        .map_err(|e| Failure::registration(format!("creating {}: {e}", dir.display())))?;
    let tmp = dir.join(format!(
        "{}.tmp-{}",
        protocol::DLL_FILE_NAME,
        std::process::id()
    ));
    std::fs::write(&tmp, dll)
        .map_err(|e| Failure::registration(format!("writing {}: {e}", tmp.display())))?;
    // What landed on disk is what will be loaded into Explorer: check it before it counts.
    let landed = std::fs::read(&tmp).map(|bytes| hash_hex(&bytes));
    if landed.ok().as_deref() != Some(wanted.as_str()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(Failure::registration(format!(
            "{} did not land intact",
            tmp.display()
        )));
    }
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(err) => {
            let _ = std::fs::remove_file(&tmp);
            // Another Arke extracted it first: fine when the bytes are the same.
            match std::fs::read(path) {
                Ok(existing) if hash_hex(&existing) == wanted => Ok(()),
                _ => Err(Failure::registration(format!(
                    "putting the DLL at {}: {err}",
                    path.display()
                ))),
            }
        }
    }
}

/// Tells the shell file associations changed, so the verb is picked up at once.
fn associations_changed() {
    // SAFETY: plain shell notification, no pointers.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// Whether this exe is a program set aside by a failed update or install, running as
/// `arke.exe.kept`: that name goes again once the real name is free, so a registration
/// naming it would be left pointing at a path that no longer exists, and the copy that
/// later has its name back would be refused as another program holding the keys. The
/// folder handler keeps the same guard (`exe_follow::name_before_setup` in the app).
fn set_aside_name(exe: &Path) -> bool {
    exe.to_str()
        .and_then(|exe| exe.strip_suffix(".kept"))
        .map(Path::new)
        .is_some_and(|before| {
            before
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        })
}

/// Makes the registration current for this exe and the embedded DLL, extracting and writing
/// whatever is missing. Refuses (writing nothing) when another program holds a key Arke
/// needs. The trigger only ever runs after this has succeeded.
/// Returns whether this call wrote the registration (Explorer may need a moment, and a
/// retry, before its association cache sees a verb written milliseconds ago).
fn ensure_registered(dll: &[u8]) -> Result<bool, Failure> {
    if dll.is_empty() {
        return Err(Failure::at(
            "EXTRACT",
            "this build carries no Start-pin DLL".into(),
        ));
    }
    let exe = std::env::current_exe()
        .map_err(|e| Failure::registration(format!("finding this exe: {e}")))?;
    if set_aside_name(&exe) {
        return Err(Failure::registration(format!(
            "this program is set aside as {}; not registering that name",
            exe.display()
        )));
    }
    let dll_path = dll_path_for(dll)?;
    let state = registration::state(&UserRegistry, &dll_path, &exe)
        .map_err(|e| Failure::registration(e.to_string()))?;
    if let registration::State::Occupied(what) = state {
        return Err(Failure::registration(format!(
            "{what} is held by another program"
        )));
    }
    extract_dll(&dll_path, dll)?;
    let mut wrote = false;
    if state != registration::State::Current {
        let store = backup_store()?;
        let written = registration::register(&UserRegistry, &store, &dll_path, &exe)
            .map_err(|e| Failure::registration(e.to_string()))?;
        wrote = written;
        if written {
            associations_changed();
        }
        // Read it back: what Explorer will resolve must be exactly this registration.
        let after = registration::state(&UserRegistry, &dll_path, &exe)
            .map_err(|e| Failure::registration(e.to_string()))?;
        if after != registration::State::Current {
            return Err(Failure::registration(format!(
                "the registration did not read back as current: {after:?}"
            )));
        }
    }
    Ok(wrote)
}

/// Whether the registration names this exe (the uninstaller's question). Only reads.
#[must_use]
pub fn registered_to_this_exe() -> bool {
    let (Some(registered), Ok(exe)) = (
        registration::registered_exe(&UserRegistry),
        std::env::current_exe(),
    ) else {
        return false;
    };
    peer::same_path(&registered, &exe)
}

/// Undoes the registration (only Arke's own values; another program's stay) and deletes the
/// extracted DLLs. A DLL Explorer still has loaded can't be deleted yet; that is logged, and
/// the versioned folder is inert without the registration.
pub fn remove() -> Result<(), Failure> {
    let store = backup_store()?;
    let undone = registration::unregister(&UserRegistry, &store)
        .map_err(|e| Failure::registration(e.to_string()))?;
    if undone.values > 0 {
        associations_changed();
    }
    if let Some(root) = dll_root()
        && let Err(err) = std::fs::remove_dir_all(&root)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!(
            "start-pin: {} could not be deleted ({err}); it is inert without the registration",
            root.display()
        );
    }
    Ok(())
}

/// Keeps the registration in step with the setting, at startup and when it changes. On:
/// registers ahead of the first click — a first registration, a repair of one naming this
/// exe, or one whose exe is gone (a moved copy). A registration already current for this
/// exe and DLL is left untouched (no registry rewrite on every start); one naming another
/// copy that is still there is left alone — the one registration names the copy that last
/// used the feature, and a click repoints it. Off: unregisters and deletes the DLLs.
pub fn follow(enabled: bool, dll: &[u8]) -> Result<(), Failure> {
    if !enabled {
        return remove();
    }
    if dll.is_empty() {
        // A build without the DLL (a dev build): the menu item is hidden, and an existing
        // registration is left for a build that can serve it.
        return Ok(());
    }
    let exe = std::env::current_exe()
        .map_err(|e| Failure::registration(format!("finding this exe: {e}")))?;
    if set_aside_name(&exe) {
        // Set aside by a failed update or install: the name goes again, and a
        // registration naming it would strand the copy that gets its name back.
        log::info!(
            "start-pin: not registered while this program is {}",
            exe.display()
        );
        return Ok(());
    }
    let dll_path = dll_path_for(dll)?;
    let state = registration::state(&UserRegistry, &dll_path, &exe)
        .map_err(|e| Failure::registration(e.to_string()))?;
    if let registration::State::Occupied(what) = &state {
        log::warn!("start-pin: {what} is held by another program; leaving it alone");
        return Ok(());
    }
    let registered = registration::registered_exe(&UserRegistry);
    let registered_exists = registered.as_deref().is_some_and(Path::exists);
    // The registered exe may spell this exe's path differently (case, slashes): that is
    // still this copy, so it counts as naming this exe for the repair decision.
    let named = registered.as_deref().map(|named| {
        if peer::same_path(named, &exe) {
            exe.as_path()
        } else {
            named
        }
    });
    if registration::register_on_startup(&state, named, &exe, registered_exists) {
        ensure_registered(dll).map(|_| ())
    } else {
        Ok(())
    }
}

/// Whether this process's architecture is the machine's own. An x64 Arke on ARM64 Windows
/// would register an x64 DLL Explorer (ARM64) can't load, so the menu item hides there.
#[must_use]
pub fn host_arch_matches() -> bool {
    const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
    const IMAGE_FILE_MACHINE_ARM64: u16 = 0xAA64;
    let expected = if cfg!(target_arch = "aarch64") {
        IMAGE_FILE_MACHINE_ARM64
    } else {
        IMAGE_FILE_MACHINE_AMD64
    };
    let mut process_machine = windows::Win32::System::SystemInformation::IMAGE_FILE_MACHINE(0);
    let mut native_machine = windows::Win32::System::SystemInformation::IMAGE_FILE_MACHINE(0);
    // SAFETY: a pseudo handle for this process, needing no closing.
    let process = unsafe { GetCurrentProcess() };
    // SAFETY: both out pointers are valid.
    let asked = unsafe {
        IsWow64Process2(
            process,
            &raw mut process_machine,
            Some(&raw mut native_machine),
        )
    };
    match asked {
        Ok(()) => native_machine.0 == expected,
        Err(err) => {
            log::warn!("start-pin: IsWow64Process2 failed ({err}); offering the item anyway");
            true
        }
    }
}

/// A throwaway `.arke-start-pin` file in `%TEMP%`, deleted on drop.
struct TempRequest(PathBuf);

impl TempRequest {
    fn create(nonce: &str) -> Result<Self, Failure> {
        let path = std::env::temp_dir().join(format!("arke-{nonce}{}", protocol::EXTENSION));
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| Failure::registration(format!("creating {}: {e}", path.display())))?;
        Ok(Self(path))
    }
}

impl Drop for TempRequest {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The pipe Arke serves one request on, with its overlapped event.
struct Pipe {
    handle: peer::OwnedHandle,
    event: peer::OwnedHandle,
}

impl Pipe {
    /// Creates the pipe for `nonce`: one instance, byte mode, remote clients refused, and an
    /// ACL naming only the current user.
    fn create(nonce: &str) -> Result<Self, Failure> {
        let sid = peer::own_user_sid()
            .filter(|sid| is_plain_sid(sid))
            .ok_or_else(|| Failure::at("PIPE", "reading this user's SID".into()))?;
        // The SID goes into SDDL text, so only a plain numeric SID may through (checked
        // above); the descriptor is protected, with full access for this user alone.
        let sddl = wide(&format!("D:P(A;;GA;;;{sid})"));
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: sddl is NUL-terminated and valid for the call; descriptor is
        // system-allocated and freed below.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &raw mut descriptor,
                None,
            )
        }
        .map_err(|e| {
            Failure::at_hresult(
                "PIPE",
                format!("the pipe's security descriptor: {e}"),
                e.code().0,
            )
        })?;
        // SAFETY: the descriptor was allocated by the call above; freed on drop.
        let descriptor = unsafe { Owned::new(HLOCAL(descriptor.0)) };
        let attrs = SECURITY_ATTRIBUTES {
            nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).unwrap_or(0),
            lpSecurityDescriptor: (*descriptor).0,
            bInheritHandle: false.into(),
        };
        let name = wide(&protocol::pipe_name(nonce));
        // SAFETY: name is NUL-terminated; attrs and the descriptor outlive the call.
        let handle = unsafe {
            CreateNamedPipeW(
                PCWSTR(name.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                65536,
                65536,
                0,
                Some(&raw const attrs),
            )
        };
        if handle.is_invalid() || handle == INVALID_HANDLE_VALUE {
            return Err(Failure::at_hresult(
                "PIPE",
                "creating the Start-pin pipe".into(),
                windows::core::Error::from_thread().code().0,
            ));
        }
        // SAFETY: CreateEventW returns a new handle that only this pipe holds.
        let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.map_err(|e| {
            Failure::at_hresult("PIPE", format!("creating the pipe event: {e}"), e.code().0)
        })?;
        Ok(Self {
            handle: peer::OwnedHandle(handle),
            event: peer::OwnedHandle(event),
        })
    }

    /// Waits for the overlapped operation in `overlapped` until `deadline`, cancelling it on
    /// timeout so the caller's buffers are safe to drop. Returns the bytes transferred.
    fn wait(&self, overlapped: &OVERLAPPED, deadline: Instant) -> Result<u32, Failure> {
        let left = deadline.saturating_duration_since(Instant::now());
        let ms = u32::try_from(left.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: the event is this pipe's, set by the overlapped operation.
        let waited = unsafe { WaitForSingleObject(self.event.0, ms) };
        if waited == WAIT_TIMEOUT {
            // SAFETY: cancels this pipe's pending operation; the wait below lets it finish
            // before any buffer it touches goes away.
            let _ = unsafe { CancelIoEx(self.handle.0, Some(&raw const *overlapped)) };
            // SAFETY: as above; the cancelled operation signals the event.
            let _ = unsafe { WaitForSingleObject(self.event.0, INFINITE) };
            return Err(Failure::timeout("Explorer did not answer in time".into()));
        }
        if waited != WAIT_OBJECT_0 {
            return Err(Failure::timeout(format!(
                "waiting for Explorer failed ({:#x})",
                waited.0
            )));
        }
        let mut transferred = 0u32;
        // SAFETY: the operation has finished; transferred is a valid out pointer.
        unsafe {
            GetOverlappedResult(
                self.handle.0,
                &raw const *overlapped,
                &raw mut transferred,
                false,
            )
        }
        .map_err(|e| Failure::timeout(format!("the pipe exchange failed: {e}")))?;
        Ok(transferred)
    }

    fn overlapped(&self) -> OVERLAPPED {
        // SAFETY: the event is this pipe's; reset so only this operation sets it.
        let _ = unsafe { ResetEvent(self.event.0) };
        OVERLAPPED {
            hEvent: self.event.0,
            ..Default::default()
        }
    }

    /// Starts accepting the DLL's connection; [`Pipe::connected`] waits for it. Started
    /// before Explorer is asked to run the verb, so the DLL never finds nobody listening.
    fn begin_connect(&self) -> Connect<'_> {
        // Boxed: the kernel holds this address until the accept completes, so it must not
        // move when the `Connect` value does.
        let mut overlapped = Box::new(self.overlapped());
        // SAFETY: the handle is a fresh pipe instance; the boxed overlapped outlives the
        // wait in `connected`, which is the only way out of the returned value.
        let started = unsafe { ConnectNamedPipe(self.handle.0, Some(&raw mut *overlapped)) };
        Connect {
            pipe: self,
            overlapped,
            started,
        }
    }

    fn write_all(&self, bytes: &[u8], deadline: Instant) -> Result<(), Failure> {
        let mut done = 0;
        while done < bytes.len() {
            let mut overlapped = self.overlapped();
            let mut written = 0u32;
            // SAFETY: the slice is valid until `wait` returns; written is a valid out
            // pointer the overlapped completion also reports through.
            let started = unsafe {
                WriteFile(
                    self.handle.0,
                    Some(&bytes[done..]),
                    Some(&raw mut written),
                    Some(&raw mut overlapped),
                )
            };
            let transferred = match started {
                Ok(()) => written,
                Err(err) if err.code() == ERROR_IO_PENDING.to_hresult() => {
                    self.wait(&overlapped, deadline)?
                }
                Err(err) => {
                    return Err(Failure::timeout(format!("sending the request: {err}")));
                }
            };
            if transferred == 0 {
                return Err(Failure::timeout("the pipe closed mid-request".into()));
            }
            done += transferred as usize;
        }
        Ok(())
    }

    fn read_exact(&self, buf: &mut [u8], deadline: Instant) -> Result<(), Failure> {
        let mut done = 0;
        while done < buf.len() {
            let mut overlapped = self.overlapped();
            let mut read = 0u32;
            // SAFETY: the slice is writable until `wait` returns; read is a valid out
            // pointer the overlapped completion also reports through.
            let started = unsafe {
                ReadFile(
                    self.handle.0,
                    Some(&mut buf[done..]),
                    Some(&raw mut read),
                    Some(&raw mut overlapped),
                )
            };
            let transferred = match started {
                Ok(()) => read,
                Err(err) if err.code() == ERROR_IO_PENDING.to_hresult() => {
                    self.wait(&overlapped, deadline)?
                }
                Err(err) => {
                    return Err(Failure::timeout(format!("reading the reply: {err}")));
                }
            };
            if transferred == 0 {
                return Err(Failure::timeout("the pipe closed without a reply".into()));
            }
            done += transferred as usize;
        }
        Ok(())
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        // SAFETY: the handle is this pipe's; disconnecting ends the instance cleanly.
        let _ = unsafe { DisconnectNamedPipe(self.handle.0) };
    }
}

/// A connection being accepted ([`Pipe::begin_connect`]).
struct Connect<'a> {
    pipe: &'a Pipe,
    overlapped: Box<OVERLAPPED>,
    started: windows::core::Result<()>,
}

impl Connect<'_> {
    fn connected(self, deadline: Instant) -> Result<(), Failure> {
        match self.started {
            Ok(()) => Ok(()),
            // The DLL connected before the accept was posted: connected all the same.
            Err(err) if err.code() == ERROR_PIPE_CONNECTED.to_hresult() => Ok(()),
            Err(err) if err.code() == ERROR_IO_PENDING.to_hresult() => {
                self.pipe.wait(&self.overlapped, deadline).map(|_| ())
            }
            Err(err) => Err(Failure::timeout(format!("accepting the DLL: {err}"))),
        }
    }
}

/// Whether `sid` is a plain numeric SID (`S-1-5-21-...`), safe to put into SDDL text.
fn is_plain_sid(sid: &str) -> bool {
    sid.strip_prefix("S-1-").is_some_and(|rest| {
        !rest.is_empty()
            && sid.len() <= 184
            && rest
                .split('-')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// This thread in a COM apartment for the exchange, uninitialized on drop when this call
/// joined it.
struct Apartment(bool);

impl Apartment {
    fn join() -> Self {
        // SAFETY: first COM call on this thread, or a repeat of the same apartment.
        let joined = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        // S_OK and S_FALSE both need balancing; RPC_E_CHANGED_MODE means the thread is
        // already in the multithreaded apartment, which marshals the calls just as well.
        Self(joined.is_ok())
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the CoInitializeEx in `join`, on the same thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// Explorer's shell dispatch, reached through the desktop window: the one caller whose
/// `ShellExecute` loads the bridge DLL into explorer.exe. The stage names the step
/// (`DISPATCH1`..=`DISPATCH8`, in the order below) so a failure screenshot says which
/// link broke, not just that the chain did.
fn explorer_dispatch() -> Result<IShellDispatch2, Failure> {
    let failed = |stage: &'static str, what: &str, err: windows::core::Error| {
        Failure::at_hresult(stage, format!("{what}: {err}"), err.code().0)
    };
    // SAFETY: plain COM call on this apartment thread.
    let windows: IShellWindows =
        unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER) }
            .map_err(|e| failed("DISPATCH1", "asking for the shell windows", e))?;
    let empty = VARIANT::default();
    let mut hwnd = 0i32;
    // SAFETY: the variants are empty (the desktop), hwnd is a valid out pointer.
    let desktop: IDispatch = unsafe {
        windows.FindWindowSW(
            &raw const empty,
            &raw const empty,
            SWC_DESKTOP,
            &raw mut hwnd,
            SWFO_NEEDDISPATCH,
        )
    }
    .map_err(|e| failed("DISPATCH2", "finding the desktop window", e))?;
    match dispatch_from(desktop) {
        Ok(dispatch) => Ok(dispatch),
        Err(first) => {
            // The desktop's view is not always the one that answers (its background
            // object refused an interface on a real PC while Explorer folder windows
            // were open): any Explorer window's dispatch is the same caller, so try
            // each before giving up. The desktop's failure is the one reported.
            log::warn!("start-pin: the desktop dispatch failed ({first}); trying shell windows");
            // SAFETY: plain COM call on this apartment thread.
            if let Ok(count) = unsafe { windows.Count() } {
                for index in 0..count {
                    let at = i4_variant(index);
                    // SAFETY: plain COM call; the variant is a window index.
                    let Ok(window) = (unsafe { windows.Item(&at) }) else {
                        continue;
                    };
                    if let Ok(dispatch) = dispatch_from(window) {
                        return Ok(dispatch);
                    }
                }
            }
            Err(first)
        }
    }
}

/// Steps 3..=8 of [`explorer_dispatch`], from one shell window's dispatch object to
/// Explorer's `IShellDispatch2`.
fn dispatch_from(window: IDispatch) -> Result<IShellDispatch2, Failure> {
    let failed = |stage: &'static str, what: &str, err: windows::core::Error| {
        Failure::at_hresult(stage, format!("{what}: {err}"), err.code().0)
    };
    let provider: IServiceProvider = window
        .cast()
        .map_err(|e| failed("DISPATCH3", "the window's service provider", e))?;
    let service = SID_STopLevelBrowser;
    // SAFETY: plain COM call; the service id is the top-level browser's.
    let browser: IShellBrowser = unsafe { provider.QueryService(&raw const service) }
        .map_err(|e| failed("DISPATCH4", "the window's browser", e))?;
    // SAFETY: plain COM call on the browser.
    let view = unsafe { browser.QueryActiveShellView() }
        .map_err(|e| failed("DISPATCH5", "the view", e))?;
    // The background object is asked for as IDispatch and only then cast: asking
    // GetItemObject for IShellFolderViewDual directly is refused with E_NOINTERFACE
    // (the view hands out its automation object as IDispatch; the dual interface is
    // on that object, not on the view's answer). This was the real-PC failure
    // REG-DISPATCH-0x80004002 — before the verb was ever triggered, so the
    // registration was never reached. Pulse's client and this crate's own
    // redirection guard both take the IDispatch first.
    // SAFETY: plain COM call; the background object is the folder view's automation object.
    let item: IDispatch = unsafe { view.GetItemObject(SVGIO_BACKGROUND) }
        .map_err(|e| failed("DISPATCH6", "the automation object", e))?;
    let dual: IShellFolderViewDual = item
        .cast()
        .map_err(|e| failed("DISPATCH7", "the folder view dual", e))?;
    // SAFETY: plain COM call; Application is Explorer's shell dispatch.
    let application = unsafe { dual.Application() }
        .map_err(|e| failed("DISPATCH8", "Explorer's shell dispatch", e))?;
    application
        .cast()
        .map_err(|e| failed("DISPATCH8", "Explorer's shell dispatch", e))
}

/// A `VT_BSTR` VARIANT holding a copy of `text`; freed with `VariantClear`.
fn bstr_variant(text: &str) -> VARIANT {
    let mut variant = VARIANT::default();
    // SAFETY: every VARIANT has its type tag in this arm of the union; a default one is
    // VT_EMPTY.
    let inner = unsafe { &mut *variant.Anonymous.Anonymous };
    inner.vt = VT_BSTR;
    inner.Anonymous.bstrVal = std::mem::ManuallyDrop::new(BSTR::from(text));
    variant
}

/// A `VT_I4` VARIANT.
fn i4_variant(value: i32) -> VARIANT {
    let mut variant = VARIANT::default();
    // SAFETY: as in `bstr_variant`.
    let inner = unsafe { &mut *variant.Anonymous.Anonymous };
    inner.vt = VT_I4;
    inner.Anonymous.lVal = value;
    variant
}

/// A fresh nonce: a GUID in the one form the DLL accepts.
fn nonce() -> Result<String, Failure> {
    // SAFETY: plain COM call; the GUID is written into the returned value.
    let guid = unsafe { CoCreateGuid() }
        .map_err(|e| Failure::registration(format!("minting a nonce: {e}")))?;
    let text = format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        guid.data1,
        guid.data2,
        guid.data3,
        guid.data4[0],
        guid.data4[1],
        guid.data4[2],
        guid.data4[3],
        guid.data4[4],
        guid.data4[5],
        guid.data4[6],
        guid.data4[7],
    );
    debug_assert!(protocol::is_nonce(&text));
    Ok(text)
}

/// Checks the two links Explorer's trigger depends on, from this process, before asking
/// Explorer: the association must resolve for the throwaway extension and verb, and COM
/// must be able to create the bridge class (which loads the extracted DLL here, where a
/// load failure reports its real `HRESULT` instead of vanishing inside Explorer). A
/// failure here is the failure, named; Explorer being unable to do what this process just
/// did is then the remaining, separately-coded possibility (`TRIGGER`).
fn preflight() -> Result<(), Failure> {
    use windows::Win32::UI::Shell::{
        ASSOCF_NONE, ASSOCSTR_COMMAND, AssocQueryStringW, IExecuteCommand,
    };
    // What the shell association resolves the verb to, for the log either way.
    let extension = wide(protocol::EXTENSION);
    let verb = wide(protocol::VERB);
    let mut len = 0u32;
    // SAFETY: extension and verb are NUL-terminated; a null buffer only asks the length.
    let asked = unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_COMMAND,
            PCWSTR(extension.as_ptr()),
            PCWSTR(verb.as_ptr()),
            None,
            &raw mut len,
        )
    };
    log::info!(
        "start-pin: association for {} verb {} resolves with {asked:?} (length {len})",
        protocol::EXTENSION,
        protocol::VERB
    );
    let class = windows::core::GUID::from_u128(protocol::CLSID_U128);
    // SAFETY: plain COM call on this apartment thread; the object is dropped at once and
    // its Execute is never called here (the DLL only serves inside Explorer).
    let created: windows::core::Result<IExecuteCommand> =
        unsafe { CoCreateInstance(&class, None, CLSCTX_INPROC_SERVER) };
    created.map(|_| ()).map_err(|e| {
        Failure::at_hresult(
            "COM",
            format!("creating the Start-pin bridge class in this process: {e}"),
            e.code().0,
        )
    })
}

/// Pins `path` to Start, or unpins it, through Explorer. `dll` is the embedded bridge DLL.
/// Blocking, with a 15 s deadline; call from a background thread.
pub fn invoke(path: &Path, pin: bool, dll: &[u8]) -> Result<(), Failure> {
    let deadline = Instant::now() + DEADLINE;
    if std::fs::metadata(path).is_err() {
        return Err(Failure::unsupported(
            format!("{} does not exist", path.display()),
            0x8007_0002_u32.cast_signed(), // HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND)
        ));
    }
    // Registration first, verified current: only then may Explorer be asked to run the verb.
    let wrote_registration = ensure_registered(dll)?;
    if wrote_registration {
        // The registration was written milliseconds ago. Explorer resolves associations
        // from a cache the change notification flushes asynchronously, so a trigger in
        // the same instant can still meet "no association" for the throwaway extension
        // (the first click on a fresh registration failed exactly there; a registration
        // written at install time, as other bridges do, never races it). Give the
        // notification a head start, and retry a refused trigger below.
        std::thread::sleep(Duration::from_millis(600));
    }
    let _apartment = Apartment::join();
    preflight()?;
    let dispatch = explorer_dispatch()?;
    // A refused trigger (nobody connected) is retried a few times with a fresh nonce,
    // pipe and throwaway file: the association cache may still be catching up, and a
    // retry costs nothing — no request was sent, so nothing can have been pinned twice.
    // Once the DLL connects, the attempt is final either way.
    let mut attempt = 0;
    loop {
        attempt += 1;
        match attempt_once(&dispatch, path, pin, deadline) {
            Ok(()) => return Ok(()),
            Err((err, retryable)) => {
                if !retryable || attempt >= 4 || Instant::now() >= deadline {
                    return Err(err);
                }
                log::warn!("start-pin: trigger attempt {attempt} refused ({err}); retrying");
                associations_changed();
                std::thread::sleep(Duration::from_millis(800));
            }
        }
    }
}

/// One trigger-and-exchange attempt. The `bool` says whether a refusal happened before
/// the DLL connected, when retrying cannot double-apply anything.
fn attempt_once(
    dispatch: &IShellDispatch2,
    path: &Path,
    pin: bool,
    deadline: Instant,
) -> Result<(), (Failure, bool)> {
    let nonce = nonce().map_err(|e| (e, false))?;
    let pipe = Pipe::create(&nonce).map_err(|e| (e, false))?;
    let temp = TempRequest::create(&nonce).map_err(|e| (e, false))?;
    // The accept is posted before the trigger, so the DLL always finds Arke listening.
    let connect = pipe.begin_connect();
    let file = BSTR::from(temp.0.to_string_lossy().as_ref());
    let mut args = bstr_variant(&nonce);
    let mut directory = VARIANT::default();
    let mut operation = bstr_variant(protocol::VERB);
    let mut show = i4_variant(0); // SW_HIDE
    // SAFETY: plain COM call; the variants live until cleared below.
    let triggered = unsafe { dispatch.ShellExecute(&file, &args, &directory, &operation, &show) };
    for variant in [&mut args, &mut directory, &mut operation, &mut show] {
        // SAFETY: each variant is cleared once, here, after the call.
        let _ = unsafe { VariantClear(variant) };
    }
    // A refused trigger with nobody connecting is a setup failure; the DLL may still have
    // connected despite the refusal, so give it a short grace either way.
    let connect_deadline = if triggered.is_err() {
        deadline.min(Instant::now() + Duration::from_millis(1200))
    } else {
        deadline
    };
    if let Err(err) = connect.connected(connect_deadline) {
        return Err(match triggered {
            Err(trigger) => (
                Failure::at_hresult(
                    "TRIGGER",
                    format!("Explorer refused the Start-pin verb: {trigger}"),
                    trigger.code().0,
                ),
                true,
            ),
            Ok(()) => (err, true),
        });
    }
    // Whoever connected must be this session's explorer.exe, as this user. The nonce and
    // the pipe's ACL are not proof on their own.
    let mut client = 0u32;
    // SAFETY: the pipe is connected; client is a valid out pointer.
    let named = unsafe { GetNamedPipeClientProcessId(pipe.handle.0, &raw mut client) }.is_ok();
    if !named || !peer::is_expected_peer(client, &peer::explorer_image()) {
        return Err((
            Failure::at(
                "PEER",
                format!(
                    "the Start-pin pipe's client (pid {client}) is not this session's Explorer"
                ),
            ),
            false,
        ));
    }
    let request = Request {
        pin,
        path: path.as_os_str().encode_wide().collect(),
    };
    pipe.write_all(&request.encode(), deadline)
        .map_err(|e| (e, false))?;
    let mut reply = [0u8; 4];
    pipe.read_exact(&mut reply, deadline)
        .map_err(|e| (e, false))?;
    let result = i32::from_le_bytes(reply);
    match result {
        0 => Ok(()),
        code if code == Failure::timeout(String::new()).hresult => Err((
            Failure::timeout(format!("{} did not change state in time", path.display())),
            false,
        )),
        code if protocol::is_bridge_stage(code) => Err((
            Failure::at_hresult(
                "BRIDGE",
                format!(
                    "the bridge inside Explorer stopped at {}",
                    protocol::bridge_stage_name(code)
                ),
                code,
            ),
            false,
        )),
        code => Err((
            Failure::unsupported(
                format!(
                    "Windows would not {} {}",
                    if pin { "pin" } else { "unpin" },
                    path.display()
                ),
                code,
            ),
            false,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_sid_goes_into_sddl() {
        assert!(is_plain_sid("S-1-5-21-1004336348-1177238915-682003330-512"));
        assert!(!is_plain_sid(""));
        assert!(!is_plain_sid("S-1-5-21-1)(A;;GA;;;WD"));
        assert!(!is_plain_sid("WD"));
    }

    #[test]
    fn a_program_set_aside_is_known_by_its_name() {
        assert!(set_aside_name(Path::new(r"C:\Arke\arke.exe.kept")));
        assert!(set_aside_name(Path::new(r"C:\Arke\ARKE.EXE.kept")));
        assert!(!set_aside_name(Path::new(r"C:\Arke\arke.exe")));
        assert!(!set_aside_name(Path::new(r"C:\Arke\arke.kept")));
        assert!(!set_aside_name(Path::new(r"C:\Arke\arke.exe.old")));
    }

    #[test]
    fn the_dll_lives_under_its_hash() {
        // The recogniser in arke-core and the folder made here must agree.
        let path = dll_path_for(b"dll bytes").expect("LOCALAPPDATA in tests");
        let text = path.to_string_lossy().into_owned();
        assert!(text.ends_with(r"\arke_start_pin.dll"), "{text}");
        assert!(text.contains(r"\Arke\start-pin\"), "{text}");
        assert_ne!(dll_path_for(b"other bytes").unwrap(), path);
    }
}
