// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Plugin patch (arke-drive-colors): a color per drive, so tabs (and, in the fuller mode,
//! folder icons and the sidebar's drive rows) say at a glance which drive they are on.
//! Asked for upstream in Koimsurai/Arke#2086; this is an independent implementation for the
//! custom build, not the prototype from that issue.
//!
//! The color is worked out from the drive letter alone (golden-angle hues, so neighbouring
//! letters are far apart), which makes it the same on every launch and needs no stored table.
//! A network share or a saved server location is colored by its server's name, a WSL distro
//! by the distro's name; a place with no drive and no server (Home, Settings, a phone) gets
//! no color. The automatic color is only the default: Settings can give a drive (or a
//! server) a color of its own (`drive_color_custom`), and removing it returns to automatic.

use std::collections::BTreeMap;
use std::path::Path;

use gpui::Rgba;

/// The setting `drive_colors`: where drive colors show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DriveColors {
    /// Nowhere: Arke's stock look.
    Off,
    /// On the tabs, and on the sidebar's drive rows as the legend. The default, so the
    /// custom build shows the difference it was asked for without a trip to Settings.
    #[default]
    Tabs,
    /// On the tabs and the sidebar's drive rows, and on folder icons in the file list.
    TabsAndFolders,
}

impl DriveColors {
    /// Tabs (and the sidebar's drive rows) are colored.
    pub(crate) const fn tabs(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Folder icons in the file list are colored too.
    pub(crate) const fn folders(self) -> bool {
        matches!(self, Self::TabsAndFolders)
    }
}

/// The user's own colors by drive or server key ([`key_of`]): `#RRGGBB` values, stored in
/// settings as `drive_color_custom`. A key with no entry, or a value that isn't a color,
/// keeps the automatic color.
pub(crate) type Custom = BTreeMap<String, String>;

/// What a path's color is keyed by: the drive letter (`C`), or a server's or distro's
/// lowercase name. `None` where there is neither: a page, a phone, a relative path.
pub(crate) fn key_of(path: &Path) -> Option<String> {
    key_of_text(&path.to_string_lossy())
}

fn key_of_text(text: &str) -> Option<String> {
    let text = text
        .strip_prefix(r"\\?\")
        .or_else(|| text.strip_prefix(r"\??\"))
        .unwrap_or(text);
    let bytes = text.as_bytes();
    // A drive letter only when the colon ends it or a separator follows: on Linux `D:foo`
    // is a legal folder name, not the D: drive.
    if bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || matches!(bytes[2], b'\\' | b'/'))
    {
        return Some((bytes[0].to_ascii_uppercase() as char).to_string());
    }
    if let Some(rest) = text.strip_prefix(r"\\") {
        let mut parts = rest.split(['\\', '/']).filter(|p| !p.is_empty());
        let server = parts.next()?;
        if server.eq_ignore_ascii_case("wsl.localhost") || server.eq_ignore_ascii_case("wsl$") {
            return parts.next().map(str::to_lowercase);
        }
        return Some(server.to_lowercase());
    }
    if let Some((_, rest)) = text.split_once("://") {
        let host = rest.split(['/', '\\']).next()?;
        let host = host.rsplit('@').next().unwrap_or(host);
        let host = host.split(':').next().unwrap_or(host);
        if !host.is_empty() {
            return Some(host.to_lowercase());
        }
    }
    None
}

/// The hue (0..360) of the drive or server `path` is on, or `None` where there is neither:
/// a page, a phone, a relative path. The same path always gives the same hue.
pub(crate) fn hue_of(path: &Path) -> Option<f32> {
    hue_of_text(&path.to_string_lossy())
}

/// A path's drive color, the user's own where they set one: the exact color for a tab's
/// edge bar and a sidebar icon, its hue for the wash and folder icons (whose lightness
/// follows the theme, so text and folders stay readable in either).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tint {
    pub(crate) hue: f32,
    exact: Option<Rgba>,
}

impl Tint {
    /// The color itself: the user's, or the automatic one at the theme's lightness.
    pub(crate) fn base(self) -> Rgba {
        self.exact.unwrap_or_else(|| base(self.hue))
    }

    /// The wash behind a tab's title (see [`tab_wash`]).
    pub(crate) fn wash(self, active: bool) -> Rgba {
        let mut color = self.base();
        color.a = tab_wash(self.hue, active).a;
        color
    }

    /// The wash behind a sidebar drive row or a Home drive card: the drive's color
    /// (the user's own where set) a little stronger than a tab's, since the row is the
    /// legend the tabs are read against; stronger again on the current or picked row.
    /// Alpha stays low enough that the theme's text over it keeps its contrast.
    pub(crate) fn row_wash(self, active: bool) -> Rgba {
        let mut color = self.base();
        color.a = match (crate::theme::is_dark(), active) {
            (true, true) => 0.38,
            (true, false) => 0.22,
            (false, true) => 0.30,
            (false, false) => 0.18,
        };
        color
    }
}

/// `path`'s drive color with the user's `custom` colors over the automatic ones.
pub(crate) fn resolve(path: &Path, custom: &Custom) -> Option<Tint> {
    let hue = hue_of(path)?;
    let exact = key_of(path)
        .and_then(|key| custom.get(&key))
        .and_then(|value| parse_hex(value));
    Some(Tint {
        hue: exact.map_or(hue, hue_of_rgb),
        exact,
    })
}

/// `#RRGGBB` (the `#` optional) as a color.
pub(crate) fn parse_hex(text: &str) -> Option<Rgba> {
    let text = text.trim().trim_start_matches('#');
    if text.len() != 6 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(text, 16).ok()?;
    Some(Rgba {
        r: ((value >> 16) & 0xff) as f32 / 255.,
        g: ((value >> 8) & 0xff) as f32 / 255.,
        b: (value & 0xff) as f32 / 255.,
        a: 1.,
    })
}

/// A color as `#RRGGBB`, for the settings editor.
pub(crate) fn hex_of(color: Rgba) -> String {
    let channel = |c: f32| (c.clamp(0., 1.) * 255.).round() as u32;
    format!(
        "#{:02X}{:02X}{:02X}",
        channel(color.r),
        channel(color.g),
        channel(color.b)
    )
}

/// The hue of an RGB color; a gray's is 0, which only tints its folder icons red-ish at
/// folder lightness — a gray custom color still draws gray on tabs and in the sidebar.
fn hue_of_rgb(color: Rgba) -> f32 {
    let (r, g, b) = (color.r, color.g, color.b);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    if max - min < f32::EPSILON {
        return 0.;
    }
    let hue = if max == r {
        60. * (((g - b) / (max - min)) % 6.)
    } else if max == g {
        60. * ((b - r) / (max - min) + 2.)
    } else {
        60. * ((r - g) / (max - min) + 4.)
    };
    if hue < 0. { hue + 360. } else { hue }
}

fn hue_of_text(text: &str) -> Option<f32> {
    let text = text
        .strip_prefix(r"\\?\")
        .or_else(|| text.strip_prefix(r"\??\"))
        .unwrap_or(text);
    let bytes = text.as_bytes();
    // A drive letter, local or mapped: `C:\...`, `C:` or `C:/...`.
    if bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || matches!(bytes[2], b'\\' | b'/'))
    {
        let letter = f32::from(bytes[0].to_ascii_uppercase() - b'A');
        return Some((letter * 137.508) % 360.);
    }
    // A share or a WSL distro: `\\server\share`, `\\wsl.localhost\Ubuntu`, `\\wsl$\Ubuntu`.
    if let Some(rest) = text.strip_prefix(r"\\") {
        let mut parts = rest.split(['\\', '/']).filter(|p| !p.is_empty());
        let server = parts.next()?;
        if server.eq_ignore_ascii_case("wsl.localhost") || server.eq_ignore_ascii_case("wsl$") {
            return parts.next().map(|distro| name_hue(distro));
        }
        return Some(name_hue(server));
    }
    // A saved server location: `sftp://user@host/path`, `davs://host/path`.
    if let Some((_, rest)) = text.split_once("://") {
        let host = rest.split(['/', '\\']).next()?;
        let host = host.rsplit('@').next().unwrap_or(host);
        let host = host.split(':').next().unwrap_or(host);
        if !host.is_empty() {
            return Some(name_hue(host));
        }
    }
    None
}

/// A stable hue for a server or distro name (FNV-1a over its lowercase form).
fn name_hue(name: &str) -> f32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in name.bytes() {
        hash ^= u32::from(byte.to_ascii_lowercase());
        hash = hash.wrapping_mul(0x0100_0193);
    }
    (hash % 3600) as f32 / 10.
}

/// HSL to RGB, alpha 1. `hue` in degrees, `saturation` and `lightness` in 0..1.
fn hsl(hue: f32, saturation: f32, lightness: f32) -> Rgba {
    let c = (1. - (2. * lightness - 1.).abs()) * saturation;
    let x = c * (1. - ((hue / 60.) % 2. - 1.).abs());
    let m = lightness - c / 2.;
    let (r, g, b) = match hue {
        h if h < 60. => (c, x, 0.),
        h if h < 120. => (x, c, 0.),
        h if h < 180. => (0., c, x),
        h if h < 240. => (0., x, c),
        h if h < 300. => (x, 0., c),
        _ => (c, 0., x),
    };
    Rgba {
        r: r + m,
        g: g + m,
        b: b + m,
        a: 1.,
    }
}

/// The drive's own color, for a tab's edge bar, its outline and a sidebar drive icon:
/// bright enough to tell apart on either theme, never behind text.
pub(crate) fn base(hue: f32) -> Rgba {
    if crate::theme::is_dark() {
        hsl(hue, 0.65, 0.62)
    } else {
        hsl(hue, 0.70, 0.42)
    }
}

/// The wash behind a tab's title: the drive's color at low alpha, stronger on the active
/// tab. Text keeps the theme's own color over it, so contrast is the theme's, barely moved.
pub(crate) fn tab_wash(hue: f32, active: bool) -> Rgba {
    let mut color = base(hue);
    color.a = match (crate::theme::is_dark(), active) {
        (true, true) => 0.34,
        (true, false) => 0.16,
        (false, true) => 0.26,
        (false, false) => 0.13,
    };
    color
}

/// A folder icon in the drive's color: (back, front, deep back, paper, lip), the layers
/// [`crate::explorer::kind_icon`] draws, at the amber folder's lightnesses in this hue.
pub(crate) fn folder_palette(hue: f32) -> (Rgba, Rgba, Rgba, Rgba, Rgba) {
    if crate::theme::is_dark() {
        (
            hsl(hue, 0.55, 0.42),
            hsl(hue, 0.60, 0.55),
            hsl(hue, 0.55, 0.34),
            hsl(hue, 0.25, 0.82),
            hsl(hue, 0.65, 0.68),
        )
    } else {
        (
            hsl(hue, 0.65, 0.52),
            hsl(hue, 0.75, 0.64),
            hsl(hue, 0.65, 0.42),
            hsl(hue, 0.40, 0.92),
            hsl(hue, 0.80, 0.76),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drive letter's hue is fixed by the letter alone: same across case, path depth and
    /// launches, and neighbouring letters (C, D, E) land far apart.
    #[test]
    fn drive_hues_are_stable_and_apart() {
        assert_eq!(
            hue_of(Path::new(r"C:\Users")),
            hue_of(Path::new(r"c:\windows"))
        );
        assert_eq!(hue_of(Path::new(r"D:\")), hue_of(Path::new("D:/Work")));
        let (c, d, e) = (
            hue_of(Path::new(r"C:\")).unwrap(),
            hue_of(Path::new(r"D:\")).unwrap(),
            hue_of(Path::new(r"E:\")).unwrap(),
        );
        for (a, b) in [(c, d), (d, e), (c, e)] {
            let apart = (a - b).abs().min(360. - (a - b).abs());
            assert!(apart > 60., "{a} and {b} are too close");
        }
        // The verbatim form of the same drive is the same drive.
        assert_eq!(hue_of(Path::new(r"\\?\C:\x")), Some(c));
    }

    /// Shares, WSL distros and saved servers are colored by name; a place with no drive
    /// and no server gets no color rather than a wrong one.
    #[test]
    fn servers_are_colored_by_name_and_pages_not_at_all() {
        assert_eq!(
            hue_of(Path::new(r"\\NAS\docs")),
            hue_of(Path::new(r"\\nas\media\film"))
        );
        assert_ne!(
            hue_of(Path::new(r"\\wsl.localhost\Ubuntu")),
            hue_of(Path::new(r"\\wsl.localhost\Debian"))
        );
        assert_eq!(
            hue_of(Path::new("sftp://me@nas:22/docs")),
            hue_of(Path::new(r"\\nas\docs"))
        );
        assert_eq!(hue_of(Path::new("relative\\folder")), None);
        assert_eq!(hue_of(Path::new("")), None);
    }

    /// The stored names are the setting's values in `settings.json`, and Tabs is the
    /// default a settings file without the key loads as.
    #[test]
    fn stored_names_round_trip() {
        assert_eq!(DriveColors::default(), DriveColors::Tabs);
        for (value, stored) in [
            (DriveColors::Off, "\"off\""),
            (DriveColors::Tabs, "\"tabs\""),
            (DriveColors::TabsAndFolders, "\"tabs_and_folders\""),
        ] {
            assert_eq!(serde_json::to_string(&value).unwrap(), stored);
            assert_eq!(serde_json::from_str::<DriveColors>(stored).unwrap(), value);
        }
        assert!(!DriveColors::Off.tabs() && !DriveColors::Off.folders());
        assert!(DriveColors::Tabs.tabs() && !DriveColors::Tabs.folders());
        assert!(DriveColors::TabsAndFolders.tabs() && DriveColors::TabsAndFolders.folders());
    }

    /// A custom color replaces the automatic one for its drive only, by exact value on
    /// tabs and by hue for folders; removing it (or a value that isn't a color) is
    /// automatic again.
    #[test]
    fn custom_colors_override_the_automatic_one() {
        let mut custom = Custom::new();
        custom.insert("D".to_string(), "#00FF00".to_string());
        custom.insert("nas".to_string(), "not a color".to_string());
        let d = resolve(Path::new(r"D:\Work"), &custom).unwrap();
        assert_eq!(d.base(), parse_hex("#00FF00").unwrap());
        assert!((d.hue - 120.).abs() < 1.);
        // Another drive, and a server whose value isn't a color, stay automatic.
        let e = resolve(Path::new(r"E:\"), &custom).unwrap();
        assert_eq!(e.hue, hue_of(Path::new(r"E:\")).unwrap());
        assert_eq!(e.base(), base(e.hue));
        let nas = resolve(Path::new(r"\\NAS\docs"), &custom).unwrap();
        assert_eq!(nas.base(), base(nas.hue));
        // Reset: no entry, automatic again.
        custom.remove("D");
        assert_eq!(
            resolve(Path::new(r"D:\"), &custom).unwrap().base(),
            base(hue_of(Path::new(r"D:\")).unwrap())
        );
        // A sidebar row's wash is the custom color itself, stronger when current.
        let mut custom = Custom::new();
        custom.insert("D".to_string(), "#00FF00".to_string());
        let d = resolve(Path::new(r"D:\"), &custom).unwrap();
        let (rest, current) = (d.row_wash(false), d.row_wash(true));
        assert_eq!((rest.r, rest.g, rest.b), (0., 1., 0.));
        assert!(current.a > rest.a && rest.a > 0. && current.a < 0.5);
        assert_eq!(key_of(Path::new(r"d:\x")).as_deref(), Some("D"));
        assert_eq!(key_of(Path::new(r"\\NAS\docs")).as_deref(), Some("nas"));
        assert_eq!(hex_of(parse_hex("#1a2B3c").unwrap()), "#1A2B3C");
    }
}
