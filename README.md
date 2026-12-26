<p align="center"><img src="crates/app/assets/brand/arke.svg" width="96" alt="Arke_Custom logo"></p>

<h1 align="center">Arke_Custom</h1>

<p align="center"><b>A file explorer for Windows that never freezes.</b><br>
GPU-rendered, written in Rust, one small exe.</p>

<p align="center">
  <a href="https://github.com/cilxe/Arke_Custom/stargazers"><img src="https://img.shields.io/github/stars/cilxe/Arke_Custom?style=flat&label=stars&color=c2410c" alt="GitHub stars"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-c2410c" alt="Windows 10 and 11">
  <a href="#linux-preview"><img src="https://img.shields.io/badge/Linux-beta-c2410c" alt="Linux beta"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-c2410c" alt="AGPL-3.0"></a>
</p>

<h2 align="center">✨ Arke_Custom — What's new vs. upstream</h2>

> [!IMPORTANT]
> **Arke_Custom** is a custom build of the official [Arke](https://github.com/Koimsurai/Arke)
> (based on upstream **v0.15.0**), adding seven features:
>
> 1. **Name-conflict handling** — Settings › File operations › Copy and move › *On name conflict*:
>    **Ask every time / Replace all / Keep both / Skip**, saved persistently, so pasting same-name
>    files no longer asks every time. When a file is replaced, the original is **moved to the
>    Recycle Bin first** and the new file placed only after that succeeds; if recycling fails
>    (file in use, network share, too large, no permission) the item fails with a report instead of
>    silently overwriting, and **Ctrl+Z restores the original**.
> 2. **Drive colors** — every drive gets a stable automatic color, **customizable per drive**
>    (preset palette or `#RRGGBB`, with reset). Tabs, sidebar drive-row backgrounds and home drive
>    cards are tinted by drive color, the active tab stands out, and folder icons can be tinted too.
>    Settings › Appearance › Colors › *Drive colors*: **Off / Tabs / Tabs and folders**.
> 3. **Pin to Start** (Windows only) — the context menu's *Pin to Start* / *Unpin from Start*
>    work from Arke, run through File Explorer the way Windows requires. The first click
>    registers a small bridge DLL for your user only (HKCU, no administrator), extracted to
>    `%LOCALAPPDATA%\Arke\start-pin`; nothing is written before that. It works in the
>    portable and installed copies alike — there is one registration per user, naming the
>    Arke copy that last used the feature, and a click from another copy repoints it.
>    Settings › Integration › *Pin to Start from the context menu* turns it off, which
>    hides the item, unregisters and deletes the extracted DLL. The x64 build on ARM64
>    Windows hides the item, because Explorer there couldn't load its DLL.
> 4. **Properties details** — Properties gains a read-only *Details* card: on Windows the
>    system's own property groups (the fields Explorer's Details tab shows), on Linux a
>    general group plus media fields. Right-click any field to **copy its value, its field
>    name, or both**.
> 5. **Jump to a pinned tab** — Settings › Tabs and windows › *Jump to a pinned tab for its
>    folder* (off by default, independent of *One tab per folder*): opening a folder that a
>    pinned tab already shows jumps to that tab instead of opening a new one, even when the
>    folder was asked to open in the background.
> 6. **Preview** — Space Quick Look and the side pane show PE version info for exe/dll
>    files; the main window title bar stays draggable during Space preview (the preview
>    follows), and a preview can pop out into a standalone window where further Space
>    previews open as tabs.
> 7. **Keep administrator rights** (Windows only) — started as administrator, Arke opens its
>    own window with those rights until it closes (title marked *(Administrator)*, never the
>    resident process), so writing to protected folders there asks no more UAC prompts.
>    Settings › Integration › *Keep administrator rights when started as administrator*
>    (on by default) turns it off and restores handing over to the normal Arke.
>
> On Linux the conflict default, the Properties details (general + media groups) and the
> pinned-tab jump apply, but trash-first replace (local files), drive colors and Pin to
> Start are Windows features (saved server locations are colored by server name on both).
> Everything else is upstream Arke.

<p align="center"><b>English</b> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.de.md">Deutsch</a> · <a href="README.es.md">Español</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.ru.md">Русский</a> · <a href="README.fr.md">Français</a> · <a href="README.ko.md">한국어</a></p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/assets/hero-dark.webp">
  <img src=".github/assets/hero.webp" alt="Arke_Custom showing a folder with the preview pane and its context menu">
</picture>

<div align="center">

### Download Arke_Custom

**Arke_Custom builds are published on this repository's
[Releases](https://github.com/cilxe/Arke_Custom/releases) page** — Windows x64 and ARM64
(installer and portable), Linux x86_64 and aarch64 (tarball, `.deb`, `.rpm` and Arch packages),
each with a `.sha256` checksum. If no build is listed yet, build from source — see
[Building from source](#building-from-source). The downloads on the upstream
[Koimsurai/Arke](https://github.com/Koimsurai/Arke/releases) page are the **official Arke**, without
the custom features above.

Not sure which one? Most PCs are x64. Needs Windows 10 version 1809, Windows Server 2019 or later.

[Arke_Custom releases](https://github.com/cilxe/Arke_Custom/releases) · [Linux preview](#linux-preview)

</div>

> [!IMPORTANT]
> The official Arke is published only on [GitHub Releases](https://github.com/Koimsurai/Arke/releases) and through the [Scoop bucket](https://github.com/Koimsurai/scoop-bucket), with a mirror on [SourceForge](https://sourceforge.net/projects/arke/). Other download sites aren't run by me, and their files don't match the official releases; `arke-explorer.com` and `github.com/arke-file-explorer` [serve malware](https://github.com/Koimsurai/Arke/issues/1034). Every release lists SHA-256 checksums to check against, and Arke_Custom never asks for administrator rights when it first starts. **Arke_Custom (this custom build) is published only in this repository, [cilxe/Arke_Custom](https://github.com/cilxe/Arke_Custom).**

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>22 s</h3>to copy 20,000 small files<br><sub>File Explorer: 3½ min</sub></td>
    <td align="center" width="25%"><h3>0.2 s</h3>a folder of 20,000 files to the Recycle Bin<br><sub>File Explorer: 22 s</sub></td>
    <td align="center" width="25%"><h3>3 s</h3>to find a file anywhere on C:<br><sub>File Explorer: nothing after 90 s</sub></td>
    <td align="center" width="25%"><h3>0</h3>telemetry, accounts<br>or ads<br><sub>free and open source</sub></td>
  </tr>
</table>

## Why Arke_Custom

- **It stays responsive.** Listing, sorting, thumbnails, search and file operations all run off the UI
  thread. An offline network share or a folder with 100,000 files doesn't stop you from scrolling,
  typing or switching tabs.
- **It's quick with files too.** Copies run several files at once, and a whole folder goes to the
  Recycle Bin in one step, however many files it holds.
- **It finds anything, instantly.** Arke_Custom keeps a file name index of your local drives, current the
  moment you open it.
- **It's built for many folders at once.** Tabs in a vertical sidebar, workspaces, and two panes that
  browse in sync or compare their contents.
- **It's safe with your system.** Nothing in Windows changes unless you ask for it ([what can change,
  and how it is undone](docs/system-changes.md)). Shell extensions from other programs run in a
  separate process, so a buggy one can't take Arke_Custom down.

If Arke_Custom is useful to you, a ⭐ on GitHub helps other people find it.

## Features

<table>
  <tr>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/layout-editor-dark.webp"><img src=".github/assets/layout-editor.webp" alt="Dragging the Delete button from the toolbar into the layout editor's bin"></picture><br><b>Layout editor</b><br>Drag the toolbar's buttons and the sidebar's sections right on the window, and hide what you don't use.</td>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/photos-dark.webp"><img src=".github/assets/photos.webp" alt="Scrolling through the Photos view, the months and years beside it"></picture><br><b>Photos view</b><br>Pictures at their own shapes, none cropped, with the months and years beside them.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/split-view-dark.webp"><img src=".github/assets/split-view.webp" alt="A tab split into two panes, details on the left and icons on the right"></picture><br><b>Split view</b><br>Two panes in a tab that browse in sync or compare their contents.</td>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/quick-look-dark.webp"><img src=".github/assets/quick-look.webp" alt="Quick Look showing a Markdown file"></picture><br><b>Quick Look</b><br>Space previews images, camera raw files, PDF, Office, Markdown, code, archives, videos and audio.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/context-menu-dark.webp"><img src=".github/assets/context-menu.webp" alt="Arke_Custom's context menu"></picture><br><b>A fast context menu</b><br>Arke_Custom's own, with the full Windows menu one click away.</td>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/themes-dark.webp"><img src=".github/assets/themes.webp" alt="Theme and accent color settings, light and dark"></picture><br><b>Your colors</b><br>Light, dark and dark gray themes, accent colors, and a background tint or image.</td>
  </tr>
</table>

- **Search**: as you type, in a folder or the whole computer, with filters for type, size and date, and
  inside files ([search syntax](docs/search.md)).
- **Views**: Details, List, icons, columns and Photos. Each folder remembers its view, sorting, grouping
  and columns.
- **Files**: jobs you can pause one by one, undo and redo, batch rename, and a shelf for collecting
  files.
- **Places**: network shares that fail fast when offline and take many small files at once, OneDrive
  status, phones, SFTP, WebDAV and FTP (experimental), and zip, 7z, tar and RAR archives.
- **Windows**: optionally opens folders instead of File Explorer, and scripts and launchers can talk to
  it ([integration](docs/integration.md)).
- **Keyboard and screen readers**: everything can be reached from the keyboard, every shortcut can be
  changed ([keyboard guide](docs/keyboard.md)), and it works with screen readers (checked with NVDA).

[All features](docs/features.md) · [Questions and known limitations](docs/faq.md) · [All documentation](docs/README.md) · [Changelog](CHANGELOG.md)

## Performance

<p align="center"><img src=".github/assets/responsive.gif" alt="Arke_Custom on a folder of 100,000 files: scrolling, reversing the sort and opening search while it lists them, then reporting an offline server while browsing goes on (real time)"></p>

Side by side on the same PC and the same files, each timed from the key press (the timers show real
seconds):

<p align="center"><img src=".github/assets/copy-compare.gif" alt="Copying a folder of 20,011 files (154 MB) into another folder: Arke_Custom in 22.2 s, File Explorer in 208.1 s (8× speed; the timers show real seconds)"><br><sub>Copying 20,011 files (154 MB) into another folder · 8× speed</sub></p>

<p align="center"><img src=".github/assets/delete-compare.gif" alt="Sending a folder of 20,011 files to the Recycle Bin: Arke_Custom in 0.2 s, File Explorer in 22.0 s (2× speed; the timers show real seconds)"><br><sub>Sending that folder to the Recycle Bin · 2× speed</sub></p>

<p align="center"><img src=".github/assets/search-compare.gif" alt="Searching all of C: for mintty.exe, outside the folders Windows Search indexes: Arke_Custom finds it in 3.4 s, File Explorer has no result after 90 s (6× speed; the timers show real seconds)"><br><sub>Finding one file anywhere on C: · 6× speed</sub></p>

| | Arke 0.14 | For comparison |
| --- | --- | --- |
| Copy 20,011 files (154 MB) into another folder | 22.2 s | File Explorer: 208.1 s |
| Send a folder of 20,011 files to the Recycle Bin | 0.2 s | File Explorer: 22.0 s |
| Delete a folder of 20,011 files permanently (Shift+Delete) | 9.1 s | File Explorer: 35.3 s |
| Move 20,000 files into another folder on the same drive | 33.6 s | File Explorer: 82.1 s |
| Extract 10,019 files from a ZIP | 7.7 s | File Explorer: 120.2 s |
| Copy 2,050 small files to a network share‡ | 21.8 s | File Explorer: 85.5 s |
| Copy a 1 GB text log to a network share‡ | 15.8 s | File Explorer: 46.0 s |
| Find one file anywhere on C:\* | 3.4 s | File Explorer: no result after 90 s |
| Open a folder with 1,000,000 files† | 2.5 s, 319 MB | File Pilot 0.8.5: 3.1 s, 667 MB · File Explorer: 5.7 s |
| Index a ReFS drive (1.3 million items) from scratch | 10.2 s | Everything 1.4.1: 118 s |

All on one PC with company-managed antivirus, which slows every program down. With Microsoft Defender
alone the gaps are smaller: [numbers from another PC](docs/benchmarks.md#with-microsoft-defender-alone).<br>
\* Outside the folders Windows Search indexes; inside them, File Explorer is much faster.<br>
† Arke's window took 2 to 4 s to appear at each start while the antivirus checked it. From the
window appearing to the full list: Arke 0.3 s, File Pilot 2.7 s, File Explorer 5.3 s.<br>
‡ A Windows share on a laptop over Wi-Fi (about 20 MB/s). Arke copies several files at once and asks
for SMB compression, which helps text most; already compressed files gain less.<br>
[How this was measured](docs/benchmarks.md)

## Install

Both Windows downloads are the same Arke_Custom, with the same features:

- **Installer**: adds Arke_Custom to the Start menu and to Settings › Apps, for your account without
  administrator approval, or for all users.
- **Portable**: a single exe that runs from any folder. Settings › About and updates › **Remove Arke
  from this PC** removes it.

The **official Arke** (without the custom features) can be installed with [Scoop](https://scoop.sh), which then keeps it up to date:

```bash
scoop bucket add arke https://github.com/Koimsurai/scoop-bucket
scoop install arke/arke
```

Arke_Custom builds have **update checks turned off** (this fork has no signed update channel), so get new custom builds from this repository's Releases page by hand; don't install an official Arke update over this build or the custom features are lost. The exes aren't code-signed for Windows and carry no upstream minisign signature, so SmartScreen may ask for confirmation the first time — check the `.sha256` file next to the download. The installer and the Linux packages use the same app identity as official Arke, so installing one replaces an official install (settings are kept).

### Linux preview

Arke_Custom runs on Linux too (upstream's Linux port is still a preview): X11 and Wayland,
x86_64 and aarch64. This installs the newest Arke_Custom release in your home folder, without root:

```bash
curl -fsSL https://github.com/cilxe/Arke_Custom/releases/latest/download/install.sh | sh
```

The name-conflict default, the Properties details card (general + media groups) and the
pinned-tab jump apply on Linux, but trash-first replace, drive colors and Pin to Start are
Windows features (saved server locations are colored by server name on both).

[Packages, distributions and what works so far](https://github.com/Koimsurai/Arke/issues/65)

## FAQ

<details>
<summary><b>Does AGPL affect me if I just use it, at home or at work?</b></summary>

No. The license only adds obligations when you distribute a modified Arke (or offer it over a
network); using it, including inside a company, carries none.

</details>

<details>
<summary><b>What does it change on my system, and how do I remove it?</b></summary>

Nothing unless you ask. The installer, the optional search service, the optional "Open folders in
Arke_Custom" setting and the first "Pin to Start" click write to the registry, and each is undone
when you remove it or turn it off.
[What Arke_Custom changes on your system](docs/system-changes.md) lists every key and file. Settings › About
and updates › **Remove Arke_Custom from this PC** removes it all.

</details>

<details>
<summary><b>Why does SmartScreen or my antivirus warn about it?</b></summary>

The exes aren't code-signed, and a new unsigned exe has no reputation with SmartScreen. Each release
comes with SHA-256 checksums and a VirusTotal scan, `gh attestation verify arke-<version>.exe -R
Koimsurai/Arke` confirms that an exe was built by the upstream repository's release workflow, and you can
build it from source yourself.

Some antivirus software blocks each new version until you allow it. If it stops the new version after
an update, Arke_Custom puts the version you had back and says so; allow `arke.exe` and update again.

</details>

<details>
<summary><b>Will there be a Linux or macOS version?</b></summary>

Linux is in [preview](#linux-preview). macOS comes later: a first round of research shows Arke_Custom can run
there, but there is no date yet ([where it stands](https://github.com/Koimsurai/Arke/discussions/1314)).

</details>

## What Arke_Custom won't do

These come up often and are settled; [the reasons and what to use instead](docs/what-arke-wont-do.md).

- **Plugins that run inside Arke_Custom.** Other programs work with it through the
  [integration API](docs/integration.md).
- **Put code into other programs by default.** Replacing their Open and Save dialogs would need it;
  [where that stands](https://github.com/Koimsurai/Arke/discussions/1288).
- **Run as administrator on its own.** Only the operation that needs it asks.
- **Special support for a single program.**
- **Windows' own context menu** in place of Arke_Custom's. Other programs' items are in Arke_Custom's menu too, all in
  the first level if you like.
- **Network access you didn't ask for**, or telemetry.
- **A web browser** inside Arke_Custom.
- **A setting for every preference**, or **anything that makes Arke_Custom slower**.
- **Pull requests**, until around 1.0.

## Feedback

**Settings › About and updates › Report a problem** fills in an issue with your versions, the main
settings and the latest log lines, with your account, computer, server and file names taken out. On
Windows it also says how Arke_Custom is installed (folder names hidden) and its memory use, the antivirus
products Windows Security lists and whether they are on, the antivirus file system filters, and each
drive's type, file system, Dev Drive, BitLocker lock and free space (labels hidden). You see the exact
text before anything is sent. If Arke_Custom won't start, the log is `%LOCALAPPDATA%\Arke\arke.log` (on
Linux, `~/.local/state/arke/arke.log`). Ideas and wording corrections are welcome as
[issues](https://github.com/Koimsurai/Arke/issues) too.

## Supporting upstream Arke

Arke (and this custom build) is free and open source, with no paid version, and every feature is for everyone. If you'd like to
say thanks, you can on [Ko-fi](https://ko-fi.com/koimsurai) or, with WeChat Pay or Alipay, on
[爱发电 (Afdian)](https://afdian.com/a/koimsurai).
The money goes to the upstream author, for the AI tools Arke is built with and to machines to test it on. It unlocks nothing,
and not supporting is completely fine.

## Building from source

You need Windows 10 or 11, the MSVC build tools and rustup.

```bash
cargo arke                     # run
cargo nextest run --workspace  # tests
```

[CONTRIBUTING.md](CONTRIBUTING.md) has the conventions and the release process,
[docs/architecture.md](docs/architecture.md) how the code is laid out.

## Code signing policy (upstream)

Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by
[SignPath Foundation](https://signpath.org/). Committers, reviewers and approvers:
[Koimsurai](https://github.com/Koimsurai). Only exes built by the upstream repository's release workflow on
GitHub Actions from a tagged commit are signed, and each release is approved by hand before it is
signed.

## Privacy

Arke_Custom doesn't collect or send any data about you or your files. It goes online only to check GitHub for
a new version (can be turned off), to download one, and to reach the network locations you open
yourself ([details](docs/system-changes.md#network-access)).

## Acknowledgements

Arke_Custom is built on [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui), the UI framework
of the Zed editor. The search syntax follows [Everything](https://www.voidtools.com/), the look owes a
lot to the [Files](https://files.community/) app, and the tab sidebar is a nod to the Arc browser.
Thanks to the [LINUX DO](https://linux.do) community.

Arke was the app pick of [Windows Weekly 1013](https://twit.tv/shows/windows-weekly/episodes/1013) and has
been covered by [Thurrott](https://www.thurrott.com/windows/windows-11/344630/tip-get-this-free-rust-based-file-explorer-replacement),
[Neowin](https://www.neowin.net/news/all-new-windows-11-file-explorer-shows-insane-speed-feats-vs-official-microsoft-app/),
[Wccftech](https://wccftech.com/this-free-rust-based-windows-11-file-explorer-alternative-sends-20000-files-to-the-recycle-bin-in-just-0-2-seconds-over-200x-faster-than-microsofts-own/),
[Mado no Mori](https://forest.watch.impress.co.jp/docs/review/2163895.html) (Japanese),
[WinFuture](https://winfuture.de/news,163197.html) (German),
[IT-Connect](https://www.it-connect.fr/arke-alternative-explorateur-fichiers-windows/) (French) and
[Ruan Yifeng's tech weekly #420](https://www.ruanyifeng.com/blog/2026/11/weekly-issue-420.html) (Chinese).
It is listed in [awesome-rust](https://github.com/rust-unofficial/awesome-rust),
[awesome-gpui](https://github.com/zed-industries/awesome-gpui) and on
[AlternativeTo](https://alternativeto.net/software/arke/about/).

## The name

Arke (AR-kee) is the twin sister of Iris, the Greek goddess of the rainbow and messenger of the gods.
I first wanted to call it Iris: fast, beautiful, and always carrying things from one place to another.
But everyone already knows Iris. Arke had shimmering wings too, until she sided with the Titans and
Zeus took them away. Some say she is the second, fainter rainbow beside her sister's, so look for her
next time you see a double one. The name is also a nod to the Arc browser.

## Star history

<a href="https://www.star-history.com/#Koimsurai/Arke&Date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=Koimsurai/Arke&type=Date&theme=dark">
    <img src="https://api.star-history.com/svg?repos=Koimsurai/Arke&type=Date" alt="Arke's GitHub stars over time">
  </picture>
</a>

## License

[AGPL-3.0](LICENSE). Third-party notices are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md), the
dependencies' license texts in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).

You can fork and change Arke. If you publish a modified version, keep the copyright notice, say that
it is modified, and give it its own name and logo: see [NOTICE](NOTICE) and
[TRADEMARK.md](TRADEMARK.md).

Copyright © 2026 Koimsurai ([NOTICE](NOTICE))
