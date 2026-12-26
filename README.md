<div align="center">

<img src="assets/icon.png" alt="" width="96">

# Vincents Besen

**A free, open-source cleaner for Windows that shows you everything before it changes anything.**

[![Release](https://img.shields.io/github/v/release/ventixderechte/vincents-besen-Windows-Util-Tool?color=0B7683)](https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool/releases/latest)
[![CI](https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool/actions/workflows/ci.yml/badge.svg)](https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool/actions/workflows/ci.yml)
![Windows 11](https://img.shields.io/badge/Windows-11-1F62C4)
![Rust](https://img.shields.io/badge/Rust-B4501A)
[![GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-6B42C8)](LICENSE)

### [⬇ Download the setup](https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool/releases/latest/download/Vincents-Besen-Setup.exe)

[All downloads and source code](https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool/releases/latest) · [Deutsche Version](README.de.md)

<img src="assets/screenshots/en/overview.png" alt="Overview with all areas" width="820">

</div>

"Vincents Besen" is German for "Vincent's broom". It cleans up, finds what takes up space, calms down Windows and shows which services use power. It is written in Rust, needs no extra software and speaks English and German.

<table>
<tr>
<td width="50%"><img src="assets/screenshots/en/junk.png" alt="Junk files: see what was found, choose what goes"><br><sub>Junk files: see what was found, choose what goes</sub></td>
<td width="50%"><img src="assets/screenshots/en/confirm.png" alt="Nothing is deleted without your confirmation"><br><sub>Nothing is deleted without your confirmation</sub></td>
</tr>
</table>

<p align="center"><img src="assets/screenshots/en/tweaks.png" alt="Tweaks: calm down Windows and tune it for games" width="820"></p>

## Install

1. Download [Vincents-Besen-Setup.exe](https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool/releases/latest/download/Vincents-Besen-Setup.exe).
2. Open it and confirm the question of Windows.
3. Done. You find the app in the start menu, and uninstall it like any other app.

The setup is built by GitHub from the source code you see here. Its checksum is next to it in the [release](https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool/releases/latest).

## What it does

| Page | What you can do there | Does it delete? |
|---|---|---|
| **Overview** | See how full your drives are | No |
| **Junk files** | Find temporary files, crash dumps, graphics caches and the recycle bin | Yes, what you select |
| **Browsers** | Clear the caches of Chrome, Edge, Firefox, Brave, Opera and Vivaldi, separately for each profile | Yes, what you select |
| **Disk usage** | See which folders and files take up the space, and find files by type, age and size | No |
| **Duplicates** | Find photos, videos, music, documents and archives with identical content | Only to the recycle bin |
| **Leftovers** | Find folders that removed programs may have left behind | No |
| **Startup** | See what starts with Windows and who signed it | No |
| **Privacy** | Clear the "recent items" list of Windows | Clears the list, not your files |
| **Tweaks** | Hide news and suggestions, switch off dispensable services, remove preinstalled apps, tune Windows for games | Removes the apps you select |
| **Service scanner** (in *Tweaks*) | Measures which background services use processor, memory and data right now, and who made them | No |
| **System** | See details about Windows and your hardware | No |

## What you can rely on

- **You decide.** You see the result first, choose what goes, and confirm it. Nothing runs automatically.
- **Your passwords are off limits.** Passwords, cookies and history of your browsers are neither read nor deleted.
- **It stays on your computer.** No internet access, no telemetry, no account, no ads, no background service.
- **When in doubt, it leaves files alone.** Files that are open, protected, stored in the cloud or changed since the search are skipped, and the report says so.
- **Tweaks can be undone.** Switch them off and the default of Windows applies again. Removed apps can be installed again from the Microsoft Store, but their data is gone.
- **No guessing.** The tweaks are based on documentation by Microsoft. The only exception is removing the news and widgets app, because Windows refuses the documented switch. What Microsoft advises against, such as turning off SysMain or error reports, is not offered.
- **Honest results.** After every tweak, the app reads the setting back. If Windows has refused it, the app says so.
- **No snake oil.** There is no registry cleaner, RAM booster or driver updater, on purpose.

## Before you use it

- **Files from "Junk files" and "Browsers" are deleted permanently.** They do not go to the recycle bin.
- It is tested on **Windows 11 (64-bit)** with NTFS drives only. Windows 10 should work but has not been tried.
- Three areas (Windows temp folder, Windows error reports, blue screen dumps) and most tweaks need administrator rights and only work if the app is installed in `Program Files`. The setup takes care of that. **Not every tweak has been tried on a real computer yet**, only in automated tests.
- Microsoft describes many of these tweaks for Windows Pro only. On Windows Home, some may have no effect.
- The program is not signed. Windows shows "Unknown publisher" and SmartScreen may warn you. If Smart App Control is turned on, it blocks the program.
- As the license says: there is no warranty. Keep backups of files that matter to you.

## Good to know

**Language:** The app follows the language of Windows. You can switch between English and German under *Settings*, and between light and dark.

**Locking areas:** If somebody else uses the computer, hold Ctrl+Alt and right-click an area to lock it. Do the same to unlock it. This prevents accidents, it is not a password.

**Your data:** Settings, a short history (numbers only, no file names) and log files are in `%LOCALAPPDATA%\VincentsBesen`. Delete this folder if you want to remove everything.

## Build it yourself

You need [Rust](https://rustup.rs/) (the right version is installed automatically) and the [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the workload "Desktop development with C++". Then run this in the folder of the source code:

```powershell
cargo run --release          # builds and starts the app
tools\Build-Setup.ps1        # builds the setup, needs Inno Setup 7
tools\Install.cmd            # or installs without a setup, -Remove uninstalls again
```

## For developers

```
crates/besen-core/   logic without a user interface: search, checks, deletion, Windows APIs
crates/besen-app/    the app itself, user interface in Slint (ui/) and German texts (lang/)
rules/               what "Junk files" and "Browsers" look for, as plain data
```

```powershell
cargo test --workspace      # never touches your real folders
cargo clippy --workspace --all-targets -- -D warnings
```

To pass the program on, build it with `tools\Build-Release.ps1` or `tools\Build-Setup.ps1`. Otherwise it contains the name of your Windows user.

To try deleting without risk, let a development build work on an artificial drive:

```powershell
$env:BESEN_SANDBOX = "C:\some\empty\folder"
cargo run
```

## Roadmap

What is planned next is in the [roadmap](ROADMAP.md).

## About this project

This app was **made with [Claude](https://claude.com/claude-code)**, the AI by Anthropic: I described what I wanted and made the decisions, Claude wrote the code, the tests and the texts.

It is my first public repository and a hobby. **There are no regular updates.** I work on it now and then when I have time, so answers to issues may take a while. You are welcome to fork it and build on it.

## Thanks

The idea for the tweaks comes from [WinUtil](https://github.com/ChrisTitusTech/winutil) by Chris Titus Tech (MIT license). No code was copied.

## License

[GNU General Public License, version 3](LICENSE) or later. The user interface uses [Slint](https://slint.dev/) under the GPL version 3.
