// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! "Pin to Start" behind a neutral name: the real bridge is Windows-only
//! (`crates/platform/src/windows/start_pin.rs`, with the DLL in `crates/start-pin`); elsewhere
//! the menu item never shows and these do nothing.

use std::path::Path;

#[cfg(windows)]
pub(crate) use arke_platform::windows::start_pin::{Failure, FailureKind};

/// How a pin failed, in the three shapes the menu's toast tells apart. The Windows bridge's
/// own type; this stand-in keeps the shared code compiling elsewhere.
#[cfg(not(windows))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // the stand-in's variants mirror the Windows type's
pub(crate) enum FailureKind {
    /// The bridge couldn't be set up.
    Registration,
    /// Explorer didn't answer in time.
    Timeout,
    /// Windows won't pin this object.
    Unsupported,
}

/// A failed pin. See [`FailureKind`].
#[cfg(not(windows))]
#[derive(Clone, Debug)]
pub(crate) struct Failure {
    /// Which of the three shapes it was.
    pub(crate) kind: FailureKind,
    /// The stage that failed, for [`Failure::code`].
    pub(crate) stage: &'static str,
    /// What exactly failed, for the log.
    pub(crate) detail: String,
    /// The `HRESULT` behind it.
    pub(crate) hresult: i32,
}

#[cfg(not(windows))]
impl Failure {
    /// The short diagnostic code for the toast. See the Windows type.
    pub(crate) fn code(&self) -> String {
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

#[cfg(not(windows))]
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} [{}]", self.detail, self.code())
    }
}

/// Pins `path` to Start, or unpins it. `dll` is the embedded bridge DLL. Blocking.
#[cfg(windows)]
pub(crate) fn invoke(path: &Path, pin: bool, dll: &[u8]) -> Result<(), Failure> {
    arke_platform::windows::start_pin::invoke(path, pin, dll)
}

/// Pins `path` to Start, or unpins it. Not on this system.
#[cfg(not(windows))]
pub(crate) fn invoke(_path: &Path, _pin: bool, _dll: &[u8]) -> Result<(), Failure> {
    Err(Failure {
        kind: FailureKind::Unsupported,
        stage: "NATIVE",
        detail: "pinning to Start is a Windows feature".into(),
        hresult: 0x8000_4001_u32.cast_signed(), // E_NOTIMPL
    })
}

/// Keeps the registration in step with the setting (register on, unregister off).
#[cfg(windows)]
pub(crate) fn follow(enabled: bool, dll: &[u8]) -> Result<(), Failure> {
    arke_platform::windows::start_pin::follow(enabled, dll)
}

/// Keeps the registration in step with the setting. Nothing to do here.
#[cfg(not(windows))]
pub(crate) fn follow(_enabled: bool, _dll: &[u8]) -> Result<(), Failure> {
    Ok(())
}

/// Undoes the registration and deletes the extracted DLLs (the uninstaller's step).
#[cfg(windows)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn remove() -> Result<(), Failure> {
    arke_platform::windows::start_pin::remove()
}

/// Undoes the registration. Nothing to do here.
#[cfg(not(windows))]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn remove() -> Result<(), Failure> {
    Ok(())
}

/// Whether the registration names this exe. Only reads.
#[cfg(windows)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn registered_to_this_exe() -> bool {
    arke_platform::windows::start_pin::registered_to_this_exe()
}

/// Whether the registration names this exe. It never does here.
#[cfg(not(windows))]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn registered_to_this_exe() -> bool {
    false
}

/// Whether this process's architecture is the machine's own, so Explorer could load the DLL.
#[cfg(windows)]
pub(crate) fn host_arch_matches() -> bool {
    arke_platform::windows::start_pin::host_arch_matches()
}

/// Whether Explorer could load the DLL. There is no Explorer here.
#[cfg(not(windows))]
pub(crate) fn host_arch_matches() -> bool {
    false
}
