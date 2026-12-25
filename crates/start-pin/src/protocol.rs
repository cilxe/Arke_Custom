// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! What Arke and the DLL inside Explorer agree on: the names the registration uses, the pipe
//! name, and the bytes of one request. Pure code, built on every system so the tests run
//! anywhere; the Windows-only halves are in `lib.rs` (the DLL) and arke-platform (the client).
//!
//! How a pin reaches Explorer: Windows' own Start-pin handler only answers explorer.exe, so
//! Arke asks Explorer's shell dispatch to run the verb [`VERB`] on a throwaway file whose
//! extension ([`EXTENSION`]) is registered to this crate's COM class. Explorer loads the DLL,
//! whose `Execute` gets a one-time nonce as its parameter, connects back to Arke's named pipe
//! (`\\.\pipe\Arke.StartPin.<nonce>`), reads one [`Request`], and runs the native handler from
//! inside Explorer. The reply is one `HRESULT` (little-endian `i32`).

/// Arke's own COM class for the bridge (the `DelegateExecute` of [`VERB`]). Generated for Arke;
/// it must never change, or registrations in the wild would point at a class nothing serves.
pub const CLSID: &str = "{F9202266-05B2-4827-952A-FC416FDFEF31}";
/// [`CLSID`] as a number, for `DllGetClassObject` and `CoCreateInstance`.
pub const CLSID_U128: u128 = 0xF920_2266_05B2_4827_952A_FC41_6FDF_EF31;
/// The throwaway file's extension. Nothing else uses it; it exists only so the shell has a
/// class to hang the verb on.
pub const EXTENSION: &str = ".arke-start-pin";
/// The ProgId [`EXTENSION`] points at.
pub const PROG_ID: &str = "Arke.StartPin.Request";
/// The verb Explorer is asked to run on the throwaway file.
pub const VERB: &str = "ArkeStartPin";
/// The named pipe's prefix; the nonce follows it.
pub const PIPE_PREFIX: &str = r"\\.\pipe\Arke.StartPin.";
/// The DLL's file name where Arke puts it (`%LOCALAPPDATA%\Arke\start-pin\<hash>\`).
pub const DLL_FILE_NAME: &str = "arke_start_pin.dll";
/// The registry value beside `InprocServer32`'s default that names the Arke exe which
/// registered the DLL. The DLL only takes requests from that exe; Arke reads it to tell
/// whether the registration is its own and current.
pub const ARKE_EXE_VALUE: &str = "ArkeExe";

/// Reply codes for the bridge's own stages, in `FACILITY_ITF` space so they can never be
/// mistaken for a native handler `HRESULT`: the DLL answers with one of these when it stops
/// before (or instead of) running the native handler, and Arke reports it as a bridge
/// failure at that stage rather than "Windows would not pin this".
pub const BRIDGE_NO_REGISTRATION: i32 = 0x8004_1001_u32.cast_signed();
/// The DLL could not open Arke's pipe.
pub const BRIDGE_NO_PIPE: i32 = 0x8004_1002_u32.cast_signed();
/// Whoever served the pipe was not the registered Arke.
pub const BRIDGE_PEER: i32 = 0x8004_1003_u32.cast_signed();
/// The request could not be read or did not decode.
pub const BRIDGE_REQUEST: i32 = 0x8004_1004_u32.cast_signed();

/// Whether a reply code is one of the bridge-stage codes above.
#[must_use]
pub const fn is_bridge_stage(code: i32) -> bool {
    matches!(
        code,
        BRIDGE_NO_REGISTRATION | BRIDGE_NO_PIPE | BRIDGE_PEER | BRIDGE_REQUEST
    )
}

/// A bridge-stage code's name, for the log.
#[must_use]
pub const fn bridge_stage_name(code: i32) -> &'static str {
    match code {
        BRIDGE_NO_REGISTRATION => "no registration readable inside Explorer",
        BRIDGE_NO_PIPE => "could not open Arke's pipe from inside Explorer",
        BRIDGE_PEER => "the pipe's server was not the registered Arke",
        BRIDGE_REQUEST => "the request did not arrive intact",
        _ => "an unknown bridge stage",
    }
}

/// The request format's version.
const VERSION: u32 = 1;
/// Header bytes: version, pin flag, character count, each a little-endian `u32`.
pub const HEADER_LEN: usize = 12;
const HEADER: usize = HEADER_LEN;
/// The longest path a request may name, in UTF-16 code units (Windows' own long-path limit).
const MAX_CHARACTERS: u32 = 32_767;

/// One pin or unpin, as Arke sends it and the DLL reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// Pin to Start (`true`) or unpin (`false`).
    pub pin: bool,
    /// The item's path, as UTF-16 code units (a path need not be valid Unicode).
    pub path: Vec<u16>,
}

impl Request {
    /// The request as bytes: the header, then the path's UTF-16 code units, little-endian,
    /// without a terminator.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER + self.path.len() * 2);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&u32::from(self.pin).to_le_bytes());
        let characters = u32::try_from(self.path.len()).unwrap_or(u32::MAX);
        out.extend_from_slice(&characters.to_le_bytes());
        for unit in &self.path {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out
    }

    /// The request in `bytes`, which must hold exactly one. `None` for anything malformed: a
    /// version this build doesn't speak, a pin flag that isn't 0 or 1, a character count the
    /// bytes don't match, an empty or over-long path, or a NUL inside the path.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let word = |at: usize| -> Option<u32> {
            bytes
                .get(at..at + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        if word(0)? != VERSION {
            return None;
        }
        let pin = match word(4)? {
            0 => false,
            1 => true,
            _ => return None,
        };
        let characters = word(8)?;
        if characters == 0 || characters > MAX_CHARACTERS {
            return None;
        }
        let body = bytes.get(HEADER..)?;
        if body.len() != characters as usize * 2 {
            return None;
        }
        let path: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        if path.contains(&0) {
            return None;
        }
        Some(Self { pin, path })
    }

    /// How many bytes [`Request::encode`] makes for a path of `characters` code units; the DLL
    /// reads the header first, then exactly the rest.
    #[must_use]
    pub const fn encoded_len(characters: u32) -> Option<usize> {
        if characters == 0 || characters > MAX_CHARACTERS {
            None
        } else {
            Some(HEADER + characters as usize * 2)
        }
    }

    /// The header's character count, when `header` is a header this build speaks.
    #[must_use]
    pub fn header_characters(header: &[u8]) -> Option<u32> {
        if header.len() != HEADER {
            return None;
        }
        let word = |at: usize| {
            u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
        };
        (word(0) == VERSION && word(4) <= 1).then(|| word(8))
    }
}

/// Whether `nonce` is a GUID in the one form Arke mints (`xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`,
/// hex digits either case, no braces). The nonce becomes part of a pipe name and a file name,
/// so nothing else may pass: no separators, no dots, no second word.
#[must_use]
pub fn is_nonce(nonce: &str) -> bool {
    let bytes = nonce.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(at, &b)| {
            if matches!(at, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

/// The pipe Arke listens on for `nonce`.
#[must_use]
pub fn pipe_name(nonce: &str) -> String {
    format!("{PIPE_PREFIX}{nonce}")
}

/// What the DLL should conclude while it waits for the native handler's verb to flip
/// after invoking it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipVerdict {
    /// Done: the verb flipped, or the invoke succeeded and the grace period passed.
    Success,
    /// Neither success nor failure yet; ask again.
    KeepWaiting,
    /// The invoke failed and the verb never flipped: a real failure.
    TimedOut,
}

/// The verdict for one poll of the offered verb.
///
/// The verb flipping is the strongest evidence, but it is not always forthcoming:
/// pinning a loose exe (an installer in Downloads, say) puts it on Start while the
/// handler keeps offering "Pin" for the file itself — the pin lives on the Start-menu
/// shortcut Windows made, not on the file — so a flip-only criterion reported a
/// timeout for a pin that had visibly happened (real PC, v0.14.2-custom.3). A
/// successful `InvokeCommand` from inside Explorer is therefore accepted once a
/// short grace period has passed without the flip (the grace still lets a fast flip
/// be the evidence, and gives the handler's async tail time to land). A refused
/// invoke gets no such trust: it waits the full timeout for a flip, then fails.
#[must_use]
pub fn flip_verdict(
    invoke_ok: bool,
    flipped: bool,
    elapsed: std::time::Duration,
    grace: std::time::Duration,
    timeout: std::time::Duration,
) -> FlipVerdict {
    if flipped || (invoke_ok && elapsed >= grace) {
        FlipVerdict::Success
    } else if elapsed >= timeout {
        FlipVerdict::TimedOut
    } else {
        FlipVerdict::KeepWaiting
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(pin: bool, path: &str) -> Request {
        Request {
            pin,
            path: path.encode_utf16().collect(),
        }
    }

    #[test]
    fn a_request_round_trips() {
        for pin in [true, false] {
            let sent = request(pin, r"C:\Users\kyle\資料 夾\app.exe");
            assert_eq!(Request::decode(&sent.encode()), Some(sent));
        }
        // A lone surrogate is a valid NTFS name and survives as code units.
        let sent = Request {
            pin: true,
            path: vec![0x43, 0x3A, 0x5C, 0xD800],
        };
        assert_eq!(Request::decode(&sent.encode()), Some(sent));
    }

    #[test]
    fn malformed_requests_are_refused() {
        let good = request(true, r"C:\a.txt").encode();
        let mut version = good.clone();
        version[0] = 2;
        assert_eq!(Request::decode(&version), None, "another version");
        let mut pin = good.clone();
        pin[4] = 2;
        assert_eq!(Request::decode(&pin), None, "pin flag 2");
        assert_eq!(Request::decode(&good[..good.len() - 2]), None, "cut short");
        let mut longer = good.clone();
        longer.extend_from_slice(&[0, 0]);
        assert_eq!(Request::decode(&longer), None, "trailing bytes");
        assert_eq!(Request::decode(&[]), None);
        assert_eq!(Request::decode(&good[..HEADER]), None, "header only");
        let empty = Request {
            pin: true,
            path: Vec::new(),
        };
        assert_eq!(Request::decode(&empty.encode()), None, "empty path");
        let nul = Request {
            pin: true,
            path: vec![0x43, 0, 0x61],
        };
        assert_eq!(Request::decode(&nul.encode()), None, "NUL in the path");
        // A character count past the limit, whatever the bytes say.
        let mut huge = good;
        huge[8..12].copy_from_slice(&(MAX_CHARACTERS + 1).to_le_bytes());
        assert_eq!(Request::decode(&huge), None);
    }

    #[test]
    fn the_header_says_how_much_follows() {
        let sent = request(false, r"D:\x").encode();
        assert_eq!(Request::header_characters(&sent[..HEADER]), Some(4));
        assert_eq!(Request::encoded_len(4), Some(sent.len()));
        assert_eq!(Request::encoded_len(0), None);
        assert_eq!(Request::encoded_len(MAX_CHARACTERS + 1), None);
        let mut bad = sent[..HEADER].to_vec();
        bad[0] = 9;
        assert_eq!(Request::header_characters(&bad), None);
        assert_eq!(Request::header_characters(&sent[..8]), None);
    }

    #[test]
    fn only_a_plain_guid_is_a_nonce() {
        assert!(is_nonce("f9202266-05b2-4827-952a-fc416fdfef31"));
        assert!(is_nonce("F9202266-05B2-4827-952A-FC416FDFEF31"));
        for bad in [
            "",
            "f9202266-05b2-4827-952a-fc416fdfef3",
            "{f9202266-05b2-4827-952a-fc416fdfef31}",
            "f920226605b24827952afc416fdfef31",
            r"..\f9202266-05b2-4827-952a-fc416fdfef3",
            "f9202266-05b2-4827-952a-fc416fdfef3g",
            "f9202266_05b2_4827_952a_fc416fdfef31",
            "f9202266-05b2-4827-952a-fc416fdfef31 extra",
        ] {
            assert!(!is_nonce(bad), "{bad:?}");
        }
        assert_eq!(
            pipe_name("f9202266-05b2-4827-952a-fc416fdfef31"),
            r"\\.\pipe\Arke.StartPin.f9202266-05b2-4827-952a-fc416fdfef31"
        );
    }

    #[test]
    fn a_successful_invoke_is_not_a_timeout_when_the_verb_never_flips() {
        use std::time::Duration;
        let grace = Duration::from_secs(3);
        let timeout = Duration::from_secs(10);
        let at = |secs| Duration::from_secs(secs);
        // The flip is success at once, whichever way the invoke went.
        assert_eq!(
            flip_verdict(true, true, at(0), grace, timeout),
            FlipVerdict::Success
        );
        assert_eq!(
            flip_verdict(false, true, at(9), grace, timeout),
            FlipVerdict::Success
        );
        // A successful invoke with no flip: wait out the grace, then succeed
        // (the loose-exe pin whose verb stays "Pin" — the custom.3 misreport).
        assert_eq!(
            flip_verdict(true, false, at(1), grace, timeout),
            FlipVerdict::KeepWaiting
        );
        assert_eq!(
            flip_verdict(true, false, at(3), grace, timeout),
            FlipVerdict::Success
        );
        // A refused invoke earns no trust: full wait, then a real timeout.
        assert_eq!(
            flip_verdict(false, false, at(3), grace, timeout),
            FlipVerdict::KeepWaiting
        );
        assert_eq!(
            flip_verdict(false, false, at(10), grace, timeout),
            FlipVerdict::TimedOut
        );
    }
}
