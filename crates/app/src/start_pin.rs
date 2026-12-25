// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! "Pin to Start" / "Unpin from Start" in the Windows menu, run through Explorer.
//!
//! Windows' native handler only answers explorer.exe, so the menu item can't run it the way
//! other Windows commands run. Arke intercepts the verb (as it does Share's) and asks
//! Explorer to load the bridge DLL embedded here, which does the pin from inside Explorer
//! (`crates/start-pin`, `crates/platform/src/windows/start_pin.rs`). Registration is done
//! ahead of need: at startup the DLL is extracted and the per-user keys written (HKCU, no
//! administrator), so the first click only triggers; a click registers on the spot when
//! that hasn't happened (a portable copy, a failed startup registration). There is one registration per user: it names the
//! Arke copy that last used the feature, and a click from another copy repoints it there
//! (repairing a moved exe on the way). A build without the DLL embedded (a plain
//! `cargo build`, or the wrong architecture for the machine) hides the menu item instead of
//! offering a command that can't work.

use std::path::Path;

use crate::platform::start_pin::Failure;

/// The bridge DLL for this exe's architecture, embedded by `build.rs` from
/// `ARKE_START_PIN_DLL` (`cargo xtask build` builds it first). Empty in a build that didn't
/// pass one.
const DLL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/arke_start_pin.dll"));

/// Windows' canonical verb for pinning to Start.
pub(crate) const PIN_VERB: &str = "pintostartscreen";
/// Windows' canonical verb for unpinning from Start.
pub(crate) const UNPIN_VERB: &str = "unpinfromstartscreen";

/// Whether a Windows menu verb is Pin/Unpin to Start, and which way it goes.
pub(crate) fn verb_pin(verb: &str) -> Option<bool> {
    if verb.eq_ignore_ascii_case(PIN_VERB) {
        Some(true)
    } else if verb.eq_ignore_ascii_case(UNPIN_VERB) {
        Some(false)
    } else {
        None
    }
}

/// Whether the menu item can be offered at all: Windows, a DLL embedded, and an architecture
/// Explorer can load it for (an x64 Arke on ARM64 Windows can't). The setting is the
/// caller's to check; portable copies offer it too.
pub(crate) fn available() -> bool {
    cfg!(windows) && !DLL.is_empty() && crate::platform::start_pin::host_arch_matches()
}

/// Pins `path` to Start, or unpins it. Blocking; call from a background thread.
pub(crate) fn invoke(path: &Path, pin: bool) -> Result<(), Failure> {
    crate::platform::start_pin::invoke(path, pin, DLL)
}

/// Keeps the registration in step with the setting, in the background: on registers ahead
/// of the first click (or repairs a registration naming this copy, or a copy that is
/// gone), off unregisters and deletes the extracted DLLs. A failure is only logged; the
/// click's own registration is the fallback. Portable copies follow too; when a portable
/// copy may act at startup is `follow_settings`' call.
pub(crate) fn follow(enabled: bool) {
    crate::explorer::spawn_thread("start-pin-follow", move || {
        if let Err(err) = crate::platform::start_pin::follow(enabled, DLL) {
            log::warn!("start-pin: following the setting failed: {err}");
        }
    });
}

/// Undoes the registration and deletes the extracted DLLs (the uninstaller's step).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn remove() -> Result<(), Failure> {
    crate::platform::start_pin::remove()
}

/// Whether the registration names this exe. Only reads.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn registered_to_this_exe() -> bool {
    crate::platform::start_pin::registered_to_this_exe()
}

/// `arke --start-pin <path>` / `--start-unpin <path>`: one pin, synchronously, exiting with
/// its `HRESULT` (0 on success) so scripts can check it. The path must exist; a relative one
/// is taken from the working folder.
pub(crate) fn run_cli(pin: bool, path: &Path) -> i32 {
    const E_NOTIMPL: i32 = 0x8000_4001_u32.cast_signed();
    const E_INVALIDARG: i32 = 0x8007_0057_u32.cast_signed();
    if path.as_os_str().is_empty() {
        return E_INVALIDARG;
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(dir) => dir.join(path),
            Err(_) => return E_INVALIDARG,
        }
    };
    if !available() {
        return E_NOTIMPL;
    }
    match invoke(&absolute, pin) {
        Ok(()) => 0,
        Err(err) => err.hresult,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_verbs_are_told_apart() {
        assert_eq!(verb_pin("pintostartscreen"), Some(true));
        assert_eq!(verb_pin("PinToStartScreen"), Some(true));
        assert_eq!(verb_pin("unpinfromstartscreen"), Some(false));
        assert_eq!(verb_pin("UNPINFROMSTARTSCREEN"), Some(false));
        assert_eq!(verb_pin("pintohomefile"), None);
        assert_eq!(verb_pin("open"), None);
    }
}
