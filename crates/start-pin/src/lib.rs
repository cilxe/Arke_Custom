// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Arke's "Pin to Start" bridge DLL, and the protocol it speaks with Arke ([`protocol`]).
//!
//! Windows' native Start-pin handler refuses every caller but explorer.exe, so Arke's menu
//! item can't run it directly. Instead Explorer is asked (through its own shell dispatch) to
//! run Arke's verb on a throwaway file, which loads this DLL into explorer.exe; the DLL then
//! connects back to Arke over a named pipe, takes one request, and runs the native handler
//! with Explorer's identity. See [`protocol`] for the whole exchange and its locks.
//!
//! The DLL half is Windows-only and deliberately small: no UI, no network, no logging. Every
//! entry point catches panics, `Execute` only starts a worker thread and returns, and the
//! worker ends with `FreeLibraryAndExitThread` so Explorer can unload the DLL again. On other
//! systems this crate is just the protocol, so the workspace builds and tests there.

pub mod protocol;

#[cfg(windows)]
pub mod peer;

#[cfg(windows)]
mod dll {
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{
        CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_ACCESSDENIED, E_FAIL, E_INVALIDARG,
        E_NOTIMPL, E_POINTER, GENERIC_READ, GENERIC_WRITE, HINSTANCE, HMODULE, HWND, POINT,
        S_FALSE, S_OK,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_MODE, FlushFileBuffers, OPEN_EXISTING,
        ReadFile, WriteFile,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize, IClassFactory, IClassFactory_Impl, IDataObject,
    };
    use windows::Win32::System::LibraryLoader::{
        DisableThreadLibraryCalls, FreeLibraryAndExitThread,
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GetModuleHandleExW,
    };
    use windows::Win32::System::Pipes::{GetNamedPipeServerProcessId, WaitNamedPipeW};
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        CMF_NORMAL, CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX, GCS_VERBW, IContextMenu,
        IExecuteCommand, IExecuteCommand_Impl, IInitializeCommand, IInitializeCommand_Impl,
        ILClone, ILFree, ILRemoveLastID, IShellExtInit, IShellFolder, SHBindToParent,
        SHParseDisplayName,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, DestroyMenu, DispatchMessageW, HMENU, MSG, MWMO_INPUTAVAILABLE,
        MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT, TranslateMessage,
    };
    use windows::core::{BOOL, GUID, HRESULT, IUnknown, Interface, PCSTR, PCWSTR, Ref, implement};

    use crate::peer;
    use crate::protocol::{self, Request};

    /// Windows' own Start-pin handler. It checks the caller's identity and only answers
    /// explorer.exe (or the shell experience host); running inside Explorer is the whole point
    /// of this DLL.
    const NATIVE_CLSID: GUID = GUID::from_u128(0x470C_0EBD_5D73_4D58_9CED_E91E_22E2_3282);
    /// The verbs the native handler offers, one at a time: which one is there is the state.
    const PIN_VERB: &str = "PinToStartScreen";
    const UNPIN_VERB: &str = "UnpinFromStartScreen";
    /// `CMIC_MASK_UNICODE`: `lpVerbW` is valid.
    const CMIC_MASK_UNICODE: u32 = 0x0000_4000;
    /// `CMIC_MASK_NOASYNC`: the command finishes before `InvokeCommand` returns, as far as
    /// the handler allows; the state is still polled afterwards, never assumed.
    const CMIC_MASK_NOASYNC: u32 = 0x0000_0100;
    /// How long the state may take to flip after invoking, and how often it is asked.
    const FLIP_TIMEOUT: Duration = Duration::from_secs(10);
    const FLIP_POLL: Duration = Duration::from_millis(100);
    /// After a successful invoke with no flip, how long to keep asking before the
    /// invoke's own success is accepted (see `protocol::flip_verdict`).
    const INVOKE_GRACE: Duration = Duration::from_secs(3);
    /// `HRESULT_FROM_WIN32(ERROR_TIMEOUT)`: the state never flipped.
    const HR_TIMEOUT: i32 = 0x8007_05B4_u32.cast_signed();

    /// Live COM objects and `LockServer` locks: `DllCanUnloadNow` answers from these.
    static OBJECTS: AtomicUsize = AtomicUsize::new(0);
    static LOCKS: AtomicIsize = AtomicIsize::new(0);
    /// This DLL's module handle, from `DllMain`.
    static MODULE: AtomicIsize = AtomicIsize::new(0);

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// The COM class Explorer creates for Arke's verb. It holds only the nonce Arke passed as
    /// the verb's parameter.
    #[implement(IExecuteCommand, IInitializeCommand)]
    struct StartPin {
        nonce: std::sync::OnceLock<String>,
    }

    impl Drop for StartPin {
        fn drop(&mut self) {
            OBJECTS.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl IInitializeCommand_Impl for StartPin_Impl {
        fn Initialize(
            &self,
            verb: &PCWSTR,
            _bag: Ref<windows::Win32::System::Com::StructuredStorage::IPropertyBag>,
        ) -> windows::core::Result<()> {
            // Accept whatever command name the shell passes: this class serves one verb,
            // and refusing here would only turn a shell spelling difference into a failed
            // activation. The locks that matter are in `execute` and `serve` (Explorer
            // only, the registered Arke only, a nonce-shaped parameter).
            let _ = verb;
            Ok(())
        }
    }

    impl IExecuteCommand_Impl for StartPin_Impl {
        fn SetKeyState(&self, _keys: u32) -> windows::core::Result<()> {
            Ok(())
        }
        fn SetParameters(&self, parameters: &PCWSTR) -> windows::core::Result<()> {
            if parameters.is_null() {
                return Err(E_INVALIDARG.into());
            }
            // SAFETY: a NUL-terminated string that lives for the call.
            let parameters = unsafe { parameters.to_string() }.unwrap_or_default();
            if protocol::is_nonce(&parameters) {
                let _ = self.nonce.set(parameters);
                Ok(())
            } else {
                Err(E_INVALIDARG.into())
            }
        }
        fn SetPosition(&self, _point: &POINT) -> windows::core::Result<()> {
            Ok(())
        }
        fn SetShowWindow(&self, _show: i32) -> windows::core::Result<()> {
            Ok(())
        }
        fn SetNoShowUI(&self, _no_ui: BOOL) -> windows::core::Result<()> {
            Ok(())
        }
        fn SetDirectory(&self, _directory: &PCWSTR) -> windows::core::Result<()> {
            Ok(())
        }
        fn Execute(&self) -> windows::core::Result<()> {
            // A panic must never cross into Explorer.
            let nonce = self.nonce.get().cloned();
            std::panic::catch_unwind(|| execute(nonce)).unwrap_or_else(|_| Err(E_FAIL.into()))
        }
    }

    /// [`StartPin`]'s `Execute`, once the nonce is out of the object.
    fn execute(nonce: Option<String>) -> windows::core::Result<()> {
        // Inside Explorer or nowhere: loaded into any other process (a test, a stray
        // registration), this class does nothing.
        let in_explorer =
            peer::own_image().is_some_and(|image| peer::same_path(&image, &peer::explorer_image()));
        if !in_explorer {
            return Err(E_ACCESSDENIED.into());
        }
        let Some(nonce) = nonce else {
            return Err(E_INVALIDARG.into());
        };
        // Hold the DLL loaded until the worker is done: COM may release this object (and
        // ask to unload) as soon as Execute returns. The worker's
        // FreeLibraryAndExitThread drops exactly this reference.
        let mut module = HMODULE::default();
        // SAFETY: the address is in this DLL; module is a valid out pointer. The flag
        // makes the call take a reference instead of pinning the DLL for good.
        let held = unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                PCWSTR(execute_anchor as *const u16),
                &raw mut module,
            )
        };
        if held.is_err() || module.0.is_null() {
            return Err(E_FAIL.into());
        }
        let module = module.0 as isize;
        let spawned = std::thread::Builder::new()
            .name("arke-start-pin".into())
            .spawn(move || {
                let _ = std::panic::catch_unwind(|| serve(&nonce));
                // SAFETY: module is the reference taken in Execute, and this thread runs
                // no more of this DLL's code after the call.
                unsafe { FreeLibraryAndExitThread(HMODULE(module as *mut c_void), 0) };
            });
        match spawned {
            Ok(_) => Ok(()),
            Err(_) => {
                // SAFETY: the reference taken above, dropped again since no worker took it.
                unsafe { windows::Win32::Foundation::FreeLibrary(HMODULE(module as *mut c_void)) }
                    .map_err(|_| windows::core::Error::from(E_FAIL))
            }
        }
    }

    /// An address inside this DLL for `GetModuleHandleExW`.
    fn execute_anchor() {}

    #[implement(IClassFactory)]
    struct Factory;

    impl Drop for Factory {
        fn drop(&mut self) {
            OBJECTS.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl IClassFactory_Impl for Factory_Impl {
        fn CreateInstance(
            &self,
            outer: Ref<IUnknown>,
            riid: *const GUID,
            object: *mut *mut c_void,
        ) -> windows::core::Result<()> {
            if outer.is_some() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            OBJECTS.fetch_add(1, Ordering::SeqCst);
            let unknown: IUnknown = StartPin {
                nonce: std::sync::OnceLock::new(),
            }
            .into();
            // SAFETY: riid and object come from COM as QueryInterface takes them.
            unsafe { unknown.query(riid, object) }.ok()
        }
        fn LockServer(&self, lock: BOOL) -> windows::core::Result<()> {
            if lock.as_bool() {
                LOCKS.fetch_add(1, Ordering::SeqCst);
            } else {
                LOCKS.fetch_sub(1, Ordering::SeqCst);
            }
            Ok(())
        }
    }

    /// `DllMain`: remember the module, nothing more (no work under the loader lock).
    ///
    /// # Safety
    /// Called by the loader with the usual `DllMain` contract.
    #[expect(
        unreachable_pub,
        reason = "a DLL export, reached by the loader, not by Rust"
    )]
    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn DllMain(
        module: HINSTANCE,
        reason: u32,
        _reserved: *mut c_void,
    ) -> BOOL {
        const DLL_PROCESS_ATTACH: u32 = 1;
        if reason == DLL_PROCESS_ATTACH {
            MODULE.store(module.0 as isize, Ordering::SeqCst);
            // Ignored: thread notifications are only an optimisation to skip.
            // SAFETY: module is this DLL's handle, as the loader passed it.
            let _ = unsafe { DisableThreadLibraryCalls(module.into()) };
        }
        BOOL(1)
    }

    /// `DllGetClassObject`: Arke's class only.
    ///
    /// # Safety
    /// Called by COM with the usual contract: `rclsid` and `riid` point at GUIDs, `ppv` at a
    /// writable pointer slot.
    #[expect(
        unreachable_pub,
        reason = "a DLL export, reached by the loader, not by Rust"
    )]
    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn DllGetClassObject(
        rclsid: *const GUID,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> HRESULT {
        let result = std::panic::catch_unwind(|| {
            if rclsid.is_null() || riid.is_null() || ppv.is_null() {
                return E_POINTER;
            }
            // SAFETY: the caller guarantees rclsid points at a GUID.
            if unsafe { *rclsid } != GUID::from_u128(protocol::CLSID_U128) {
                return CLASS_E_CLASSNOTAVAILABLE;
            }
            OBJECTS.fetch_add(1, Ordering::SeqCst);
            let factory: IClassFactory = Factory.into();
            // SAFETY: riid and ppv come from COM as QueryInterface takes them.
            unsafe { factory.query(riid, ppv) }
        });
        result.unwrap_or(E_FAIL)
    }

    /// `DllCanUnloadNow`: only with no objects, no locks, and no worker holding the DLL (the
    /// worker's module reference keeps Explorer from asking until it is done).
    #[expect(
        unreachable_pub,
        reason = "a DLL export, reached by the loader, not by Rust"
    )]
    #[unsafe(no_mangle)]
    pub extern "system" fn DllCanUnloadNow() -> HRESULT {
        if OBJECTS.load(Ordering::SeqCst) == 0 && LOCKS.load(Ordering::SeqCst) <= 0 {
            S_OK
        } else {
            S_FALSE
        }
    }

    /// The Arke exe the registration names, from `HKCU\Software\Classes\CLSID\{...}\
    /// InprocServer32`'s `ArkeExe` value. The DLL takes requests only from it.
    fn registered_arke_exe() -> Option<PathBuf> {
        let key = wide(&format!(
            r"Software\Classes\CLSID\{}\InprocServer32",
            protocol::CLSID
        ));
        let value = wide(protocol::ARKE_EXE_VALUE);
        let mut buf = vec![0u16; 1024];
        loop {
            let mut bytes = u32::try_from(buf.len() * 2).ok()?;
            // SAFETY: key and value are NUL-terminated; buf is writable for `bytes` bytes.
            let code = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    PCWSTR(key.as_ptr()),
                    PCWSTR(value.as_ptr()),
                    RRF_RT_REG_SZ,
                    None,
                    Some(buf.as_mut_ptr().cast()),
                    Some(&raw mut bytes),
                )
            };
            match code {
                windows::Win32::Foundation::ERROR_SUCCESS => {
                    let units = (bytes as usize / 2).min(buf.len());
                    let end = buf[..units].iter().position(|&u| u == 0).unwrap_or(units);
                    let text = String::from_utf16_lossy(&buf[..end]);
                    let path = PathBuf::from(text);
                    return path.is_absolute().then_some(path);
                }
                windows::Win32::Foundation::ERROR_MORE_DATA if buf.len() < 32_768 => {
                    buf.resize(buf.len() * 2, 0);
                }
                _ => return None,
            }
        }
    }

    /// Reads exactly `buf.len()` bytes from the pipe; `false` when the pipe ends or fails.
    fn read_exact(pipe: &peer::OwnedHandle, buf: &mut [u8]) -> bool {
        let mut done = 0;
        while done < buf.len() {
            let mut read = 0u32;
            // SAFETY: the slice is writable for the call; read is a valid out pointer.
            let ok = unsafe { ReadFile(pipe.0, Some(&mut buf[done..]), Some(&raw mut read), None) };
            if ok.is_err() || read == 0 {
                return false;
            }
            done += read as usize;
        }
        true
    }

    /// The worker: connect back to Arke, check who serves the pipe, take the request, run it,
    /// and answer with its `HRESULT`. Any failure before the request is read simply closes
    /// the pipe; Arke's deadline turns that into its timeout message.
    fn serve(nonce: &str) {
        // Every stop after connecting answers with its stage code (`protocol`), so Arke's
        // toast can name the link that broke instead of a bare timeout. Stops before
        // connecting can only be told by Arke's own codes.
        let name = wide(&protocol::pipe_name(nonce));
        // Arke creates the pipe before asking Explorer to run the verb, so it is there; the
        // wait only covers a busy instant.
        // SAFETY: name is a NUL-terminated UTF-16 string valid for the call.
        let _ = unsafe { WaitNamedPipeW(PCWSTR(name.as_ptr()), 5_000) };
        // SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION: the server may identify this
        // client (its process checks need no more), never impersonate Explorer.
        const SQOS_IDENTIFICATION: u32 = 0x0010_0000 | 0x0001_0000;
        // SAFETY: name is NUL-terminated and valid for the call.
        let opened = unsafe {
            CreateFileW(
                PCWSTR(name.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_MODE(0),
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(SQOS_IDENTIFICATION),
                None,
            )
        };
        let Ok(handle) = opened else {
            return;
        };
        let pipe = peer::OwnedHandle(handle);
        let result = serve_connected(&pipe);
        let mut written = 0u32;
        // SAFETY: the reply bytes are valid for the call; written is a valid out pointer.
        let _ = unsafe {
            WriteFile(
                pipe.0,
                Some(&result.to_le_bytes()),
                Some(&raw mut written),
                None,
            )
        };
        // SAFETY: pipe.0 is a valid pipe handle.
        let _ = unsafe { FlushFileBuffers(pipe.0) };
    }

    /// The exchange once the pipe is open: check who serves it, take the request, run it.
    /// Returns the reply code: `0`, a native `HRESULT`, or a bridge-stage code.
    fn serve_connected(pipe: &peer::OwnedHandle) -> i32 {
        let Some(arke_exe) = registered_arke_exe() else {
            return protocol::BRIDGE_NO_REGISTRATION;
        };
        // Whoever serves this pipe must be the registered Arke, in this session, as this user.
        // The nonce alone is not proof: it travelled through the shell.
        let mut server = 0u32;
        // SAFETY: pipe.0 is a connected pipe handle; server is a valid out pointer.
        let named = unsafe { GetNamedPipeServerProcessId(pipe.0, &raw mut server) }.is_ok();
        if !named || !peer::is_expected_peer(server, &arke_exe) {
            return protocol::BRIDGE_PEER;
        }
        let mut header = [0u8; protocol::HEADER_LEN];
        if !read_exact(pipe, &mut header) {
            return protocol::BRIDGE_REQUEST;
        }
        let Some(characters) = Request::header_characters(&header) else {
            return protocol::BRIDGE_REQUEST;
        };
        let Some(total) = Request::encoded_len(characters) else {
            return protocol::BRIDGE_REQUEST;
        };
        let mut bytes = header.to_vec();
        bytes.resize(total, 0);
        if !read_exact(pipe, &mut bytes[protocol::HEADER_LEN..]) {
            return protocol::BRIDGE_REQUEST;
        }
        let Some(request) = Request::decode(&bytes) else {
            return protocol::BRIDGE_REQUEST;
        };
        pin_or_unpin(&request)
    }

    /// Owned PIDLs, freed on drop.
    struct Pidls(Vec<*mut ITEMIDLIST>);

    impl Drop for Pidls {
        fn drop(&mut self) {
            for &pidl in &self.0 {
                if !pidl.is_null() {
                    // SAFETY: each pidl was allocated by the shell and not yet freed.
                    unsafe { ILFree(Some(pidl.cast_const())) };
                }
            }
        }
    }

    /// What the native handler offers for the item right now: the verb and its command offset,
    /// or `None` when it offers neither (Windows won't pin this object) or can't be asked.
    /// The handler is made fresh for every ask, so a state read is never a stale menu.
    fn offered_verb(
        parent: Option<*const ITEMIDLIST>,
        data: &IDataObject,
    ) -> Result<Option<(String, usize)>, HRESULT> {
        // SAFETY: plain COM call on this apartment thread.
        let init: IShellExtInit =
            unsafe { CoCreateInstance(&NATIVE_CLSID, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| e.code())?;
        // SAFETY: parent is a valid absolute PIDL or None; data is a live data object.
        unsafe { init.Initialize(parent, data, None) }.map_err(|e| e.code())?;
        let menu: IContextMenu = init.cast().map_err(|e| e.code())?;
        // SAFETY: creates an empty popup menu; destroyed below on every path.
        let hmenu: HMENU = unsafe { CreatePopupMenu() }.map_err(|e| e.code())?;
        let asked = query_verb(&menu, hmenu);
        // SAFETY: hmenu was created above and nothing else holds it.
        let _ = unsafe { DestroyMenu(hmenu) };
        asked.map(|found| found.map(|(verb, offset)| (verb, offset)))
    }

    /// Fills `hmenu` from `menu` and reads back which Start verb it holds.
    fn query_verb(menu: &IContextMenu, hmenu: HMENU) -> Result<Option<(String, usize)>, HRESULT> {
        // IDs start at 1, as Explorer's do; the return's code is one past the largest offset.
        // SAFETY: hmenu is a live popup menu; the ID range is the caller's to give.
        let filled = unsafe { menu.QueryContextMenu(hmenu, 0, 1, 0x7FFF, CMF_NORMAL) };
        if filled.is_err() {
            return Err(filled);
        }
        let count = usize::try_from(filled.0).unwrap_or(0);
        for offset in 0..count {
            let mut buf = [0u16; 64];
            // SAFETY: with GCS_VERBW the name buffer holds cchmax UTF-16 units; offset is a
            // command offset QueryContextMenu just handed out.
            let got = unsafe {
                menu.GetCommandString(
                    offset,
                    GCS_VERBW,
                    None,
                    windows::core::PSTR(buf.as_mut_ptr().cast()),
                    buf.len() as u32,
                )
            };
            if got.is_err() {
                continue;
            }
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let verb = String::from_utf16_lossy(&buf[..len]);
            if verb.eq_ignore_ascii_case(PIN_VERB) || verb.eq_ignore_ascii_case(UNPIN_VERB) {
                return Ok(Some((verb, offset)));
            }
        }
        Ok(None)
    }

    /// Runs the verb at `offset` on a fresh handler, the way Explorer runs a menu command.
    fn invoke_verb(parent: Option<*const ITEMIDLIST>, data: &IDataObject) -> Result<(), HRESULT> {
        // SAFETY: plain COM call on this apartment thread.
        let init: IShellExtInit =
            unsafe { CoCreateInstance(&NATIVE_CLSID, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| e.code())?;
        // SAFETY: parent is a valid absolute PIDL or None; data is a live data object.
        unsafe { init.Initialize(parent, data, None) }.map_err(|e| e.code())?;
        let menu: IContextMenu = init.cast().map_err(|e| e.code())?;
        // The offset is only meaningful for the menu QueryContextMenu filled, so fill one
        // again and take the offset from that fill, not from the earlier state read.
        // SAFETY: creates an empty popup menu; destroyed below on every path.
        let hmenu: HMENU = unsafe { CreatePopupMenu() }.map_err(|e| e.code())?;
        let found = query_verb(&menu, hmenu);
        // SAFETY: hmenu was created above and nothing else holds it.
        let _ = unsafe { DestroyMenu(hmenu) };
        let Some((_, offset)) = found? else {
            return Err(E_NOTIMPL);
        };
        let info = CMINVOKECOMMANDINFOEX {
            cbSize: u32::try_from(size_of::<CMINVOKECOMMANDINFOEX>()).unwrap_or(0),
            fMask: CMIC_MASK_UNICODE | CMIC_MASK_NOASYNC,
            hwnd: HWND::default(),
            // MAKEINTRESOURCE: the low word is the command offset.
            lpVerb: PCSTR(offset as *const u8),
            lpVerbW: PCWSTR(offset as *const u16),
            nShow: 1, // SW_SHOWNORMAL, as Explorer's own menu invocation passes
            ..Default::default()
        };
        // SAFETY: info is a fully initialized CMINVOKECOMMANDINFOEX with correct cbSize,
        // which may be passed as CMINVOKECOMMANDINFO.
        unsafe { menu.InvokeCommand((&raw const info).cast::<CMINVOKECOMMANDINFO>()) }
            .map_err(|e| e.code())
    }

    /// Pins or unpins the request's item through the native handler, from inside Explorer.
    /// Idempotent: already in the wanted state is success without invoking. Success is the
    /// verb flipping, or — when it never flips, as for a loose exe whose pin lives on the
    /// Start-menu shortcut Windows made — a successful invoke plus a short grace period
    /// (`protocol::flip_verdict`). A refused invoke is never trusted.
    fn pin_or_unpin(request: &Request) -> i32 {
        // SAFETY: first COM call on this worker thread; uninitialized below on every path
        // where it succeeded.
        let joined = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if joined.is_err() {
            return joined.0;
        }
        let result = pin_or_unpin_in_apartment(request);
        // SAFETY: balances the CoInitializeEx above, on the same thread.
        unsafe { CoUninitialize() };
        result
    }

    /// Waits `span`, pumping this thread's messages: the handler runs in our apartment, and a
    /// plain sleep could starve a window message it is waiting on.
    fn pump_for(span: Duration) {
        let millis = u32::try_from(span.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: no handles, just the message queue and the timeout.
        unsafe {
            let _ = MsgWaitForMultipleObjectsEx(None, millis, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
        loop {
            let mut message = MSG::default();
            // SAFETY: `message` is a valid out pointer; no window filter.
            if !unsafe { PeekMessageW(&raw mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                break;
            }
            // SAFETY: the message came from this thread's queue.
            let _ = unsafe { TranslateMessage(&raw const message) };
            // SAFETY: the message came from this thread's queue.
            unsafe { DispatchMessageW(&raw const message) };
        }
    }
    fn pin_or_unpin_in_apartment(request: &Request) -> i32 {
        let mut name: Vec<u16> = request.path.clone();
        name.push(0);
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        // SAFETY: name is NUL-terminated; pidl is a valid out pointer, owned by Pidls.
        let parsed =
            unsafe { SHParseDisplayName(PCWSTR(name.as_ptr()), None, &raw mut pidl, 0, None) };
        if let Err(err) = parsed {
            return err.code().0;
        }
        let mut pidls = Pidls(vec![pidl]);
        // The parent folder's PIDL for Initialize, and the item as its data object.
        // SAFETY: pidl is a valid absolute PIDL.
        let parent = unsafe { ILClone(pidl) };
        if parent.is_null() {
            return E_FAIL.0;
        }
        pidls.0.push(parent);
        // SAFETY: parent is a clone this function owns; removing its last ID leaves the
        // folder the item sits in (the desktop for a drive or a desktop item).
        let has_parent = unsafe { ILRemoveLastID(Some(parent)) }.as_bool();
        let parent = has_parent.then_some(parent.cast_const());
        let mut child: *mut ITEMIDLIST = std::ptr::null_mut();
        // SAFETY: pidl is a valid absolute PIDL; child is a valid out pointer (it points
        // into pidl, so it is not freed separately).
        let folder: IShellFolder = match unsafe { SHBindToParent(pidl, Some(&raw mut child)) } {
            Ok(folder) => folder,
            Err(err) => return err.code().0,
        };
        if child.is_null() {
            return E_FAIL.0;
        }
        // SAFETY: child is the item's ID in `folder`, valid while pidl lives.
        let data: IDataObject =
            match unsafe { folder.GetUIObjectOf(HWND::default(), &[child.cast_const()], None) } {
                Ok(data) => data,
                Err(err) => return err.code().0,
            };
        let wanted = if request.pin { UNPIN_VERB } else { PIN_VERB };
        let offered = match offered_verb(parent, &data) {
            Ok(offered) => offered,
            Err(code) => return code.0,
        };
        let Some((verb, _)) = offered else {
            // The handler offers neither verb: Windows won't pin this object.
            return E_NOTIMPL.0;
        };
        if verb.eq_ignore_ascii_case(wanted) {
            return S_OK.0;
        }
        // The flip is the best evidence; a successful invoke is accepted after the
        // grace period when no flip comes (a loose exe's verb stays "Pin" even though
        // the pin landed — that was the custom.3 timeout misreport). A refused invoke
        // still gets its full poll, then the timeout says it didn't happen.
        let invoke_ok = invoke_verb(parent, &data).is_ok();
        let started = Instant::now();
        loop {
            pump_for(FLIP_POLL);
            let flipped = matches!(
                offered_verb(parent, &data),
                Ok(Some((verb, _))) if verb.eq_ignore_ascii_case(wanted)
            );
            match protocol::flip_verdict(
                invoke_ok,
                flipped,
                started.elapsed(),
                INVOKE_GRACE,
                FLIP_TIMEOUT,
            ) {
                protocol::FlipVerdict::Success => return S_OK.0,
                protocol::FlipVerdict::TimedOut => return HR_TIMEOUT,
                protocol::FlipVerdict::KeepWaiting => {}
            }
        }
    }
}
