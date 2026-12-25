// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The per-user registration behind "Pin to Start" (`arke_start_pin::protocol` has the whole
//! exchange): three keys under `HKCU\Software\Classes`, nothing machine-wide, no administrator.
//!
//! - `CLSID\{<Arke's class>}\InprocServer32`: the DLL's path (default), `ThreadingModel` =
//!   `Apartment`, and `ArkeExe` = the exe that registered it (the DLL only takes requests
//!   from that exe, and Arke reads it to tell whether the registration is its own).
//! - `.arke-start-pin`: its ProgId, also named under `OpenWithProgids`.
//! - `Arke.StartPin.Request\shell\ArkeStartPin`: the verb, whose `command` holds an empty
//!   default and `DelegateExecute` = Arke's class, so Explorer loads the DLL for it. The
//!   same verb is registered under `SystemFileAssociations\.arke-start-pin` too: a
//!   per-user ProgId association alone was not reliably resolved by Explorer's shell
//!   dispatch on a real PC (the trigger was refused with the registration verified
//!   current), and the system-file-associations path is the one Explorer merges for
//!   extension verbs even when the ProgId side is overlooked.
//!
//! Everything goes through the folder handler's [`Registry`] trait (the app implements it
//! with the Win32 registry API; tests use its `MemoryRegistry`). Registration is lazy — the
//! first pin click writes it — and idempotent. There is one registration per user, shared by
//! every copy of Arke (installed or portable): it names the copy that last used the feature,
//! and the next click from another copy repoints it there. What was there before is backed up first
//! ([`BackupStore`]); a value somebody else set is never overwritten (registration refuses)
//! and never removed (unregistering leaves it). Turning the setting off, or uninstalling,
//! puts the keys back as they were and deletes the ones Arke created.

use std::path::{Path, PathBuf};

use arke_start_pin::protocol;
use serde::{Deserialize, Serialize};

use crate::folder_handler::{CLASSES, Error as RegistryError, RegValue, Registry, is_arke_exe};

/// File name of the backup, inside Arke's settings folder.
pub const BACKUP_FILE: &str = "start-pin-backup.json";

/// Why registering or unregistering failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A registry call failed.
    #[error("registry: {0}")]
    Registry(#[from] RegistryError),
    /// The backup could not be read or written.
    #[error("backup: {0}")]
    Backup(String),
    /// A key or value Arke needs is held by something else; nothing was written.
    #[error("{0} is held by another program")]
    Occupied(String),
    /// Not a path that can be registered: not absolute, or with a quote in it.
    #[error("not a path that can be registered: {0}")]
    NotAPath(String),
}

/// One value Arke manages: where it lives, what it should hold, and how to recognise a value
/// Arke wrote earlier (possibly by another copy of Arke, at another path).
struct Spec {
    key: String,
    value: &'static str,
    data: String,
    ours: fn(&str) -> bool,
}

fn classes_key(rest: &str) -> String {
    format!(r"{CLASSES}\{rest}")
}

/// The key of the COM class's in-process server.
fn inproc_key() -> String {
    classes_key(&format!(r"CLSID\{}\InprocServer32", protocol::CLSID))
}

/// The key of the throwaway extension.
fn extension_key() -> String {
    classes_key(protocol::EXTENSION)
}

/// The key of the verb.
fn verb_key() -> String {
    classes_key(&format!(r"{}\shell\{}", protocol::PROG_ID, protocol::VERB))
}

/// The key of the verb's command.
fn command_key() -> String {
    format!(r"{}\command", verb_key())
}

/// The key of the extension's `OpenWithProgids`.
fn open_with_key() -> String {
    classes_key(&format!(r"{}\OpenWithProgids", protocol::EXTENSION))
}

/// The verb under `SystemFileAssociations` for the extension.
fn sfa_verb_key() -> String {
    classes_key(&format!(
        r"SystemFileAssociations\{}\shell\{}",
        protocol::EXTENSION,
        protocol::VERB
    ))
}

/// The command of the `SystemFileAssociations` verb.
fn sfa_command_key() -> String {
    format!(r"{}\command", sfa_verb_key())
}

/// Every key Arke may create, deepest first (the order unregistering deletes them in).
fn our_keys() -> Vec<String> {
    vec![
        sfa_command_key(),
        sfa_verb_key(),
        classes_key(&format!(
            r"SystemFileAssociations\{}\shell",
            protocol::EXTENSION
        )),
        classes_key(&format!(r"SystemFileAssociations\{}", protocol::EXTENSION)),
        command_key(),
        verb_key(),
        classes_key(&format!(r"{}\shell", protocol::PROG_ID)),
        classes_key(protocol::PROG_ID),
        open_with_key(),
        extension_key(),
        inproc_key(),
        classes_key(&format!(r"CLSID\{}", protocol::CLSID)),
    ]
}

/// Whether `text` is a Start-pin DLL path Arke wrote: `...\Arke\start-pin\<hash>\` plus the
/// DLL's name, wherever the profile folder is.
fn is_our_dll(text: &str) -> bool {
    // Split by hand: these are Windows paths, read on any system the tests run on.
    let parts: Vec<String> = text
        .split(['\\', '/'])
        .filter(|part| !part.is_empty())
        .map(str::to_lowercase)
        .collect();
    parts.len() >= 4
        && parts[parts.len() - 1] == protocol::DLL_FILE_NAME
        && parts[parts.len() - 3] == "start-pin"
        && parts[parts.len() - 4] == "arke"
}

/// Whether `text` names an Arke exe (any copy, any version's file name).
fn is_our_exe(text: &str) -> bool {
    text.rsplit(['\\', '/']).next().is_some_and(is_arke_exe)
}

/// Every value registration writes for the DLL at `dll` and the exe at `exe`, in write order:
/// the class first and the extension last, so no moment has the extension pointing at a verb
/// whose class isn't registered yet.
fn specs(dll: &Path, exe: &Path) -> Vec<Spec> {
    vec![
        Spec {
            key: inproc_key(),
            value: "",
            data: dll.display().to_string(),
            ours: is_our_dll,
        },
        Spec {
            key: inproc_key(),
            value: "ThreadingModel",
            data: "Apartment".into(),
            // Under Arke's own class id: whatever is there is Arke's to set.
            ours: |_| true,
        },
        Spec {
            key: inproc_key(),
            value: protocol::ARKE_EXE_VALUE,
            data: exe.display().to_string(),
            ours: is_our_exe,
        },
        Spec {
            key: verb_key(),
            value: "",
            data: "Arke".into(),
            ours: |text| text == "Arke",
        },
        Spec {
            key: command_key(),
            value: "",
            data: String::new(),
            ours: str::is_empty,
        },
        Spec {
            key: command_key(),
            value: "DelegateExecute",
            data: protocol::CLSID.into(),
            ours: |text| text.eq_ignore_ascii_case(protocol::CLSID),
        },
        Spec {
            key: classes_key(protocol::PROG_ID),
            value: "",
            data: "Arke Start Pin".into(),
            ours: |text| text == "Arke Start Pin",
        },
        Spec {
            key: sfa_verb_key(),
            value: "",
            data: "Arke".into(),
            ours: |text| text == "Arke",
        },
        Spec {
            key: sfa_command_key(),
            value: "",
            data: String::new(),
            ours: str::is_empty,
        },
        Spec {
            key: sfa_command_key(),
            value: "DelegateExecute",
            data: protocol::CLSID.into(),
            ours: |text| text.eq_ignore_ascii_case(protocol::CLSID),
        },
        Spec {
            key: open_with_key(),
            value: protocol::PROG_ID,
            data: String::new(),
            ours: str::is_empty,
        },
        // The extension last, as before: no moment has it pointing at a verb whose class
        // and association paths aren't registered yet.
        Spec {
            key: extension_key(),
            value: "",
            data: protocol::PROG_ID.into(),
            ours: |text| text == protocol::PROG_ID,
        },
    ]
}

impl Spec {
    /// Whether `value` is what registration wants here.
    fn satisfied_by(&self, value: &RegValue) -> bool {
        value.as_sz().is_some_and(|text| text == self.data)
    }

    /// Whether `value` is something Arke wrote (this copy's or another's).
    fn recognises(&self, value: &RegValue) -> bool {
        value.as_sz().is_some_and(|text| (self.ours)(&text))
    }

    /// Where it lives, for an error message.
    fn whereabouts(&self) -> String {
        if self.value.is_empty() {
            self.key.clone()
        } else {
            format!(r"{}\{}", self.key, self.value)
        }
    }
}

/// What was there before Arke wrote a value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupEntry {
    /// Key, relative to `HKEY_CURRENT_USER`.
    pub key: String,
    /// Value name (`""` is the default value).
    pub value: String,
    /// The value that was there; `None` when there was none.
    pub prior: Option<RegValue>,
}

/// Everything needed to undo the registration.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backup {
    /// Format version.
    pub version: u32,
    /// Values Arke manages and what they were.
    pub entries: Vec<BackupEntry>,
}

/// Where the backup of the previous values is kept.
pub trait BackupStore: Send + Sync {
    /// The saved backup, `None` when there is none (or it was unreadable and set aside).
    fn load(&self) -> Result<Option<Backup>, Error>;
    /// Saves the backup, replacing the old one.
    fn save(&self, backup: &Backup) -> Result<(), Error>;
    /// Deletes the backup.
    fn remove(&self) -> Result<(), Error>;
}

/// A [`BackupStore`] in memory, for tests.
#[derive(Default)]
pub struct MemoryBackup(pub parking_lot::Mutex<Option<Backup>>);

impl BackupStore for MemoryBackup {
    fn load(&self) -> Result<Option<Backup>, Error> {
        Ok(self.0.lock().clone())
    }

    fn save(&self, backup: &Backup) -> Result<(), Error> {
        *self.0.lock() = Some(backup.clone());
        Ok(())
    }

    fn remove(&self) -> Result<(), Error> {
        *self.0.lock() = None;
        Ok(())
    }
}

/// The backup as a JSON file.
pub struct FileBackup(pub PathBuf);

impl BackupStore for FileBackup {
    fn load(&self) -> Result<Option<Backup>, Error> {
        let bytes = match std::fs::read(&self.0) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(Error::Backup(err.to_string())),
        };
        if let Ok(backup) = serde_json::from_slice::<Backup>(&bytes) {
            return Ok(Some(backup));
        }
        // Unreadable: keep it for the user and carry on as if there were none. Unregistering
        // still works from the values' own shapes; only a prior value would be lost.
        let aside = self.0.with_extension("json.bad");
        log::warn!("unreadable start-pin backup, moved to {}", aside.display());
        let _ = std::fs::rename(&self.0, aside);
        Ok(None)
    }

    fn save(&self, backup: &Backup) -> Result<(), Error> {
        let io = |e: std::io::Error| Error::Backup(e.to_string());
        if let Some(dir) = self.0.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let json = serde_json::to_vec_pretty(backup).map_err(|e| Error::Backup(e.to_string()))?;
        let tmp = self.0.with_extension("json.tmp");
        crate::fs::replace_file(&self.0, &tmp, json).map_err(io)
    }

    fn remove(&self) -> Result<(), Error> {
        match std::fs::remove_file(&self.0) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                Err(Error::Backup(err.to_string()))
            }
            _ => Ok(()),
        }
    }
}

/// How the registration stands for the DLL at `dll` and the exe at `exe`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Registered exactly as this copy wants it.
    Current,
    /// Arke's, but pointing at another DLL or exe (a moved or updated copy): registering
    /// again repairs it.
    Stale,
    /// Nothing of Arke's is there.
    Absent,
    /// Something Arke needs is held by another program; the key or value named.
    Occupied(String),
}

/// Reads how the registration stands. Only reads.
pub fn state(reg: &dyn Registry, dll: &Path, exe: &Path) -> Result<State, Error> {
    let mut any_ours = false;
    let mut all_current = true;
    for spec in specs(dll, exe) {
        match reg.read(&spec.key, spec.value)? {
            None => all_current = false,
            Some(value) if spec.satisfied_by(&value) => any_ours = true,
            Some(value) if spec.recognises(&value) => {
                any_ours = true;
                all_current = false;
            }
            Some(_) => return Ok(State::Occupied(spec.whereabouts())),
        }
    }
    Ok(if all_current {
        State::Current
    } else if any_ours {
        State::Stale
    } else {
        State::Absent
    })
}

/// The exe the registration names, when it is Arke's. Only reads.
pub fn registered_exe(reg: &dyn Registry) -> Option<PathBuf> {
    let value = reg.read(&inproc_key(), protocol::ARKE_EXE_VALUE).ok()??;
    let text = value.as_sz()?;
    is_our_exe(&text).then(|| PathBuf::from(text))
}

/// Whether a starting copy may write the registration to name itself: a first registration
/// (nothing of Arke's there yet, so the first Pin click doesn't pay for registering), one
/// already naming this exe (an update in place, a newer DLL), or one naming an exe that is
/// gone (a moved copy). A registration naming another copy that is still there is that
/// copy's — it was the last to use the feature — and is left for a click to repoint, so
/// merely starting this copy never steals it. `registered_exists` is whether the exe the
/// registration names is still on disk.
#[must_use]
pub fn register_on_startup(
    state: &State,
    registered: Option<&Path>,
    exe: &Path,
    registered_exists: bool,
) -> bool {
    match state {
        State::Current | State::Absent => true,
        State::Stale => registered.is_none_or(|named| named == exe || !registered_exists),
        State::Occupied(_) => false,
    }
}

/// Whether anything of Arke's registration is there (whoever's copy wrote it). Only reads.
pub fn is_registered(reg: &dyn Registry) -> bool {
    // The paths don't matter for recognising Arke's values.
    let probe = Path::new(r"C:\Arke\arke.exe");
    specs(probe, probe).iter().any(|spec| {
        reg.read(&spec.key, spec.value)
            .ok()
            .flatten()
            .is_some_and(|value| spec.recognises(&value))
    })
}

fn check_path(path: &Path) -> Result<(), Error> {
    let text = path.to_string_lossy();
    // A Windows absolute path, spelled as Windows spells it (this code is tested on Linux):
    // a drive letter or a UNC share.
    let bytes = text.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    if (drive || text.starts_with(r"\\")) && !text.contains('"') {
        Ok(())
    } else {
        Err(Error::NotAPath(text.into_owned()))
    }
}

/// Registers the bridge for the DLL at `dll` and the exe at `exe`. Idempotent: registering
/// what is already current writes nothing. A value another program set is refused, with
/// nothing written; a failure part-way rolls back to what was there. Returns whether
/// anything was written (the caller then tells the shell associations changed).
pub fn register(
    reg: &dyn Registry,
    store: &dyn BackupStore,
    dll: &Path,
    exe: &Path,
) -> Result<bool, Error> {
    check_path(dll)?;
    check_path(exe)?;
    let specs = specs(dll, exe);
    // Read everything first: an occupied value refuses the whole registration before a
    // single write, and the snapshot is both the backup and the rollback.
    let mut snapshot: Vec<BackupEntry> = Vec::new();
    let mut todo: Vec<&Spec> = Vec::new();
    for spec in &specs {
        let current = reg.read(&spec.key, spec.value)?;
        match &current {
            Some(value) if spec.satisfied_by(value) => {}
            Some(value) if spec.recognises(value) => todo.push(spec),
            Some(_) => return Err(Error::Occupied(spec.whereabouts())),
            None => todo.push(spec),
        }
        snapshot.push(BackupEntry {
            key: spec.key.clone(),
            value: spec.value.to_owned(),
            prior: current,
        });
    }
    if todo.is_empty() {
        return Ok(false);
    }
    // The backup is the first registration's snapshot: later repairs (a moved exe) must not
    // replace what unregistering should put back with Arke's own earlier values.
    let made_backup = store.load()?.is_none();
    if made_backup {
        store.save(&Backup {
            version: 1,
            entries: snapshot.clone(),
        })?;
    }
    let written = (|| -> Result<(), Error> {
        for spec in &todo {
            reg.write(&spec.key, spec.value, &RegValue::sz(&spec.data))?;
        }
        Ok(())
    })();
    if let Err(err) = written {
        // Roll back to the snapshot; the backup stays only when even that failed, so
        // unregistering can still finish the job.
        if restore_snapshot(reg, &snapshot).is_ok() && made_backup {
            let _ = store.remove();
        }
        return Err(err);
    }
    Ok(true)
}

/// Puts `snapshot`'s values back and deletes Arke's keys left empty by that.
fn restore_snapshot(reg: &dyn Registry, snapshot: &[BackupEntry]) -> Result<(), Error> {
    for entry in snapshot {
        match &entry.prior {
            Some(value) => reg.write(&entry.key, &entry.value, value)?,
            None => reg.delete_value(&entry.key, &entry.value)?,
        }
    }
    for key in our_keys() {
        reg.delete_key_if_empty(&key)?;
    }
    Ok(())
}

/// What [`unregister`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Unregistered {
    /// Values put back or removed.
    pub values: usize,
    /// Values left alone because somebody else changed them after Arke.
    pub left_alone: usize,
    /// There was anything of Arke's to undo.
    pub was_registered: bool,
}

/// Undoes the registration: Arke's values go back to what the backup says was there (or are
/// removed when there was nothing, or no backup), keys Arke created are deleted once empty,
/// and a value somebody else changed since is left exactly as it is.
pub fn unregister(reg: &dyn Registry, store: &dyn BackupStore) -> Result<Unregistered, Error> {
    let backup = store.load()?;
    let probe = Path::new(r"C:\Arke\arke.exe");
    let mut out = Unregistered::default();
    for spec in specs(probe, probe) {
        let Some(current) = reg.read(&spec.key, spec.value)? else {
            continue;
        };
        if !spec.recognises(&current) {
            // Not Arke's — unless the backup says Arke put a value here that has since been
            // replaced, which is also somebody else's now. Either way it stays.
            if backup.as_ref().is_some_and(|b| {
                b.entries
                    .iter()
                    .any(|e| e.key == spec.key && e.value == spec.value)
            }) {
                out.left_alone += 1;
                out.was_registered = true;
            }
            continue;
        }
        out.was_registered = true;
        let prior = backup.as_ref().and_then(|b| {
            b.entries
                .iter()
                .find(|e| e.key == spec.key && e.value == spec.value)
                .and_then(|e| e.prior.clone())
        });
        match prior {
            // A prior value of Arke's own (an earlier copy's) is not put back: undoing means
            // gone, not pointing at a copy that may not exist any more.
            Some(value) if !spec.recognises(&value) => {
                reg.write(&spec.key, spec.value, &value)?;
            }
            _ => reg.delete_value(&spec.key, spec.value)?,
        }
        out.values += 1;
    }
    for key in our_keys() {
        reg.delete_key_if_empty(&key)?;
    }
    if out.left_alone == 0 {
        store.remove()?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder_handler::MemoryRegistry;

    const DLL: &str = r"C:\Users\kyle\AppData\Local\Arke\start-pin\abc123\arke_start_pin.dll";
    const EXE: &str = r"D:\Program Files\Arke\arke.exe";

    fn dll() -> &'static Path {
        Path::new(DLL)
    }

    fn exe() -> &'static Path {
        Path::new(EXE)
    }

    #[test]
    fn registering_writes_the_three_keys_and_unregistering_undoes_it() {
        let reg = MemoryRegistry::default();
        let store = MemoryBackup::default();
        assert_eq!(state(&reg, dll(), exe()).unwrap(), State::Absent);
        assert!(register(&reg, &store, dll(), exe()).unwrap());
        assert_eq!(state(&reg, dll(), exe()).unwrap(), State::Current);
        assert!(is_registered(&reg));
        assert_eq!(registered_exe(&reg), Some(PathBuf::from(EXE)));
        // The values, exactly as Explorer and the DLL read them.
        assert_eq!(reg.text(&inproc_key(), "").as_deref(), Some(DLL));
        assert_eq!(
            reg.text(&inproc_key(), "ThreadingModel").as_deref(),
            Some("Apartment")
        );
        assert_eq!(
            reg.text(&inproc_key(), protocol::ARKE_EXE_VALUE).as_deref(),
            Some(EXE)
        );
        assert_eq!(
            reg.text(&extension_key(), "").as_deref(),
            Some(protocol::PROG_ID)
        );
        assert_eq!(reg.text(&verb_key(), "").as_deref(), Some("Arke"));
        assert_eq!(reg.text(&command_key(), "").as_deref(), Some(""));
        assert_eq!(
            reg.text(&command_key(), "DelegateExecute").as_deref(),
            Some(protocol::CLSID)
        );
        assert_eq!(
            reg.text(&sfa_command_key(), "DelegateExecute").as_deref(),
            Some(protocol::CLSID)
        );
        assert_eq!(
            reg.text(&open_with_key(), protocol::PROG_ID).as_deref(),
            Some("")
        );
        // Again: idempotent, no writes.
        let writes = reg.writes();
        assert!(!register(&reg, &store, dll(), exe()).unwrap());
        assert_eq!(reg.writes(), writes);
        let undone = unregister(&reg, &store).unwrap();
        assert!(undone.was_registered && undone.values == 12 && undone.left_alone == 0);
        assert_eq!(state(&reg, dll(), exe()).unwrap(), State::Absent);
        assert!(!is_registered(&reg));
        assert!(store.load().unwrap().is_none(), "the backup goes too");
        for key in our_keys() {
            assert!(!reg.key_exists(&key).unwrap(), "{key} deleted");
        }
        // Undoing nothing is fine.
        assert!(!unregister(&reg, &store).unwrap().was_registered);
    }

    #[test]
    fn a_moved_exe_is_repaired_and_the_first_backup_kept() {
        let reg = MemoryRegistry::default();
        let store = MemoryBackup::default();
        register(&reg, &store, dll(), exe()).unwrap();
        let moved = Path::new(r"E:\Apps\arke-0.14.2.exe");
        assert_eq!(state(&reg, dll(), moved).unwrap(), State::Stale);
        assert!(register(&reg, &store, dll(), moved).unwrap());
        assert_eq!(state(&reg, dll(), moved).unwrap(), State::Current);
        assert_eq!(registered_exe(&reg), Some(moved.to_path_buf()));
        // Unregistering removes Arke's values outright; the earlier exe's are not put back.
        unregister(&reg, &store).unwrap();
        assert_eq!(state(&reg, dll(), exe()).unwrap(), State::Absent);
        assert_eq!(registered_exe(&reg), None);
    }

    #[test]
    fn startup_registration_never_steals_another_copys_registration() {
        let other = Path::new(r"E:\Portable\arke-0.14.2.exe");
        // Already this copy's, or nobody's yet: a first registration happens at startup,
        // so the first Pin click doesn't have to register and trigger in one go.
        assert!(register_on_startup(
            &State::Current,
            Some(exe()),
            exe(),
            true
        ));
        assert!(register_on_startup(&State::Absent, None, exe(), false));
        assert!(!register_on_startup(
            &State::Occupied("x".into()),
            None,
            exe(),
            false
        ));
        // Stale but naming this exe (updated in place): repair.
        assert!(register_on_startup(&State::Stale, Some(exe()), exe(), true));
        // Stale and naming another copy that is still there (the last to pin, portable or
        // not): leave it; that copy's next click, or this one's, repoints it.
        assert!(!register_on_startup(
            &State::Stale,
            Some(other),
            exe(),
            true
        ));
        // Stale and naming an exe that is gone (a moved copy): repair to this one.
        assert!(register_on_startup(
            &State::Stale,
            Some(other),
            exe(),
            false
        ));
        // Stale with no exe named at all (a partial registration): repair.
        assert!(register_on_startup(&State::Stale, None, exe(), false));
    }

    #[test]
    fn another_programs_values_are_refused_and_left_alone() {
        // The extension held by somebody else: registration refuses, writes nothing.
        let reg = MemoryRegistry::default();
        let store = MemoryBackup::default();
        reg.put(&extension_key(), "", "Somebody.Else");
        let err = register(&reg, &store, dll(), exe()).unwrap_err();
        assert!(matches!(err, Error::Occupied(_)), "{err}");
        assert_eq!(reg.writes(), 0);
        assert_eq!(
            state(&reg, dll(), exe()).unwrap(),
            State::Occupied(extension_key())
        );
        // Unregistering leaves it exactly as it is.
        let undone = unregister(&reg, &store).unwrap();
        assert_eq!(undone.values, 0);
        assert_eq!(
            reg.text(&extension_key(), "").as_deref(),
            Some("Somebody.Else")
        );
        // The verb's command held by somebody else, likewise.
        let reg = MemoryRegistry::default();
        reg.put(
            &command_key(),
            "DelegateExecute",
            "{11111111-2222-3333-4444-555555555555}",
        );
        assert!(matches!(
            register(&reg, &store, dll(), exe()),
            Err(Error::Occupied(_))
        ));
        assert_eq!(reg.writes(), 0);
    }

    #[test]
    fn a_value_changed_after_arke_is_left_alone() {
        let reg = MemoryRegistry::default();
        let store = MemoryBackup::default();
        register(&reg, &store, dll(), exe()).unwrap();
        reg.put(&extension_key(), "", "Somebody.Else");
        let undone = unregister(&reg, &store).unwrap();
        assert_eq!(undone.left_alone, 1);
        assert_eq!(
            reg.text(&extension_key(), "").as_deref(),
            Some("Somebody.Else"),
            "theirs stays"
        );
        assert_eq!(registered_exe(&reg), None, "Arke's own values went");
        assert!(
            store.load().unwrap().is_some(),
            "the backup stays while something was left alone"
        );
    }

    /// A registry that fails the Nth write, for the rollback.
    struct Failing<'a> {
        inner: &'a MemoryRegistry,
        fail_at: usize,
        writes: std::sync::atomic::AtomicUsize,
    }

    impl Registry for Failing<'_> {
        fn read(&self, key: &str, value: &str) -> Result<Option<RegValue>, RegistryError> {
            self.inner.read(key, value)
        }
        fn key_exists(&self, key: &str) -> Result<bool, RegistryError> {
            self.inner.key_exists(key)
        }
        fn write(&self, key: &str, value: &str, data: &RegValue) -> Result<(), RegistryError> {
            let at = self
                .writes
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if at == self.fail_at {
                return Err(RegistryError::Registry("injected failure".into()));
            }
            self.inner.write(key, value, data)
        }
        fn delete_value(&self, key: &str, value: &str) -> Result<(), RegistryError> {
            self.inner.delete_value(key, value)
        }
        fn delete_key_if_empty(&self, key: &str) -> Result<bool, RegistryError> {
            self.inner.delete_key_if_empty(key)
        }
    }

    #[test]
    fn a_failure_part_way_rolls_back() {
        for fail_at in [0, 3, 6, 11] {
            let reg = MemoryRegistry::default();
            let store = MemoryBackup::default();
            let failing = Failing {
                inner: &reg,
                fail_at,
                writes: std::sync::atomic::AtomicUsize::new(0),
            };
            assert!(register(&failing, &store, dll(), exe()).is_err());
            assert_eq!(
                state(&reg, dll(), exe()).unwrap(),
                State::Absent,
                "fail_at {fail_at}: nothing of Arke's is left"
            );
            assert!(
                store.load().unwrap().is_none(),
                "fail_at {fail_at}: the backup of a rolled-back registration goes"
            );
            // And registering again, without the failure, works.
            assert!(register(&reg, &store, dll(), exe()).unwrap());
        }
    }

    #[test]
    fn paths_that_cant_be_registered_are_refused() {
        let reg = MemoryRegistry::default();
        let store = MemoryBackup::default();
        assert!(matches!(
            register(&reg, &store, Path::new("relative.dll"), exe()),
            Err(Error::NotAPath(_))
        ));
        assert!(matches!(
            register(&reg, &store, dll(), Path::new(r#"C:\a"b\arke.exe"#)),
            Err(Error::NotAPath(_))
        ));
        assert_eq!(reg.writes(), 0);
    }
}
