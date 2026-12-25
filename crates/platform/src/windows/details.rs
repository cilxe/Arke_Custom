// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! A file's full details, as File Explorer's Properties > Details tab lists them: every
//! field of `PKEY_PropList_FullDetails` the property system has a value for, grouped by its
//! headings and formatted for display, read-only.
//!
//! The property system loads the property handler registered for the file type, which may
//! be a third party's, and handlers can hang or crash on a damaged file: Arke calls this
//! only in its thumbnail host process (`thumb_host.rs`), like a media file's details
//! (`media_info.rs`). Nothing is ever written: the store is opened read-only (no
//! `GPS_READWRITE`) and no value is set.

use std::path::Path;

use arke_core::wide;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Storage::EnhancedStorage::PKEY_PropList_FullDetails;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VT_EMPTY;
use windows::Win32::UI::Shell::PropertiesSystem::{
    GPS_BESTEFFORT, GPS_OPENSLOWITEM, IPropertyDescription, IPropertyDescriptionList,
    IPropertyStore, PDFF_DEFAULT, PDTF_ISGROUP, PSGetNameFromPropertyKey,
};
use windows::Win32::UI::Shell::{IShellItem2, SHCreateItemFromParsingName};
use windows::core::{PCWSTR, PWSTR};

use crate::types::{DetailEntry, DetailGroup, DetailRow, group_details};
use crate::windows::fileops::Com;

/// Most fields read of one file: a handler gone wrong can't fill the host's reply (or the
/// window) with thousands of rows.
const MAX_ENTRIES: u32 = 512;

/// The full details Windows has for the file at `path`, grouped and cleaned
/// ([`group_details`]); `None` when it has none (no such file, no property handler, or one
/// that failed).
pub fn full_details(path: &Path) -> Option<Vec<DetailGroup>> {
    let _com = Com::init().ok()?;
    let w = wide(path.as_os_str());
    // SAFETY: COM is initialized on this thread; w is NUL-terminated and outlives the call.
    let item: IShellItem2 =
        unsafe { SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None) }.ok()?;
    let full_details_key = PKEY_PropList_FullDetails;
    // SAFETY: a COM call on the item made above; the key outlives it.
    let list: IPropertyDescriptionList =
        unsafe { item.GetPropertyDescriptionList(&raw const full_details_key) }.ok()?;
    // Best effort, and a slow item (a file whose handler reads it) may be opened: this is
    // the Details tab's own read, in the host process, never of a cloud placeholder (the
    // caller leaves those out, so nothing is downloaded for it).
    // SAFETY: a COM call on the item made above.
    let store: IPropertyStore =
        unsafe { item.GetPropertyStore(GPS_BESTEFFORT | GPS_OPENSLOWITEM) }.ok()?;
    // SAFETY: a COM call on the list made above.
    let count = unsafe { list.GetCount() }.ok()?.min(MAX_ENTRIES);
    let mut entries = Vec::new();
    for ix in 0..count {
        // SAFETY: a COM call on the list made above; ix is below its count.
        let Ok(desc) = (unsafe { list.GetAt::<IPropertyDescription>(ix) }) else {
            continue;
        };
        // SAFETY: a COM call on the description just got.
        let name = unsafe { desc.GetDisplayName() }.ok().and_then(take_string);
        // SAFETY: a COM call on the description just got; the mask is the one flag asked
        // about.
        let is_group = unsafe { desc.GetTypeFlags(PDTF_ISGROUP) }
            .is_ok_and(|flags| flags.0 & PDTF_ISGROUP.0 != 0);
        if is_group {
            if let Some(name) = name {
                entries.push(DetailEntry::Group(name));
            }
            continue;
        }
        let Some(name) = name else {
            continue;
        };
        let mut key = PROPERTYKEY::default();
        // SAFETY: a COM call on the description just got; key is a valid out pointer.
        if unsafe { desc.GetPropertyKey(&raw mut key) }.is_err() {
            continue;
        }
        // SAFETY: a COM call on the store made above; the key outlives it.
        let Ok(value) = (unsafe { store.GetValue(&raw const key) }) else {
            continue;
        };
        // SAFETY: every PROPVARIANT has its type tag in this arm of the union.
        if unsafe { value.Anonymous.Anonymous.vt } == VT_EMPTY {
            continue;
        }
        // SAFETY: a COM call on the description just got; the value outlives it.
        let Some(shown) = (unsafe { desc.FormatForDisplay(&raw const value, PDFF_DEFAULT) })
            .ok()
            .and_then(take_string)
        else {
            continue;
        };
        // SAFETY: the key outlives the call.
        let canonical = unsafe { PSGetNameFromPropertyKey(&raw const key) }
            .ok()
            .and_then(take_string)
            .unwrap_or_default();
        entries.push(DetailEntry::Row(DetailRow {
            key: canonical,
            name,
            value: shown,
        }));
    }
    let groups = group_details(entries);
    (!groups.is_empty()).then_some(groups)
}

/// The text of a string a property-system call allocated for this caller, freed once read.
fn take_string(text: PWSTR) -> Option<String> {
    // SAFETY: the call returned a NUL-terminated string, freed below once read.
    let out = unsafe { text.to_string() }.ok();
    // SAFETY: allocated with CoTaskMemAlloc for this caller; copied above and not used
    // after this.
    unsafe { CoTaskMemFree(Some(text.0.cast_const().cast())) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file that doesn't exist has no details.
    #[test]
    fn a_missing_file_has_no_details() {
        assert_eq!(full_details(Path::new(r"C:\no\such\clip.mp4")), None);
    }

    /// A short WAV that Windows ships, when it is there: its details are grouped, every
    /// group has fields, and none repeats what the other cards show.
    #[test]
    fn a_system_sound_has_grouped_details() {
        let windir = std::env::var("windir").unwrap_or_else(|_| r"C:\Windows".into());
        let wav = Path::new(&windir).join(r"Media\Windows Ding.wav");
        if !wav.exists() {
            return;
        }
        let groups = full_details(&wav).expect("details of a WAV");
        assert!(!groups.is_empty(), "{groups:?}");
        for group in &groups {
            assert!(!group.rows.is_empty(), "{group:?}");
            for row in &group.rows {
                assert!(!row.name.is_empty() && !row.value.is_empty(), "{row:?}");
                assert!(
                    ![
                        "System.ItemNameDisplay",
                        "System.ItemType",
                        "System.ItemFolderPathDisplay",
                        "System.DateCreated",
                        "System.DateModified",
                        "System.Size",
                    ]
                    .contains(&row.key.as_str()),
                    "{row:?} is already on another card"
                );
            }
        }
    }
}
