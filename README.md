# Vincents Besen

**A free, open-source cleaner for Windows that shows you everything before it deletes anything.**

[Deutsche Version](README.de.md)

"Vincents Besen" is German for "Vincent's broom". The app is written in Rust, needs no installation of extra runtimes, and is available in English and German.

![Search result on the page "Junk files"](assets/screenshots/junk-files.png)

## What it does

| Page | What you can do there | Does it delete? |
|---|---|---|
| **Overview** | See how full your drives are | No |
| **Junk files** | Find temporary files, crash dumps, graphics caches and the recycle bin | Yes, what you select |
| **Browsers** | Clear the caches of Chrome, Edge, Firefox, Brave, Opera and Vivaldi, separately for each profile | Yes, what you select |
| **Disk usage** | See which folders and files take up the space | No |
| **Duplicates** | Find photos, videos, music, documents and archives with identical content | Only to the recycle bin |
| **Leftovers** | Find folders that removed programs may have left behind | No |
| **Startup** | See what starts with Windows and who signed it | No |
| **Privacy** | Clear the "recent items" list of Windows | Clears the list, not your files |
| **System** | See details about Windows and your hardware | No |

## What you can rely on

- **You decide.** You see the result first, choose what goes, and confirm it. Nothing runs automatically.
- **Your passwords are off limits.** Passwords, cookies and history of your browsers are neither read nor deleted.
- **It stays on your computer.** No internet access, no telemetry, no account, no ads, no background service.
- **When in doubt, it leaves files alone.** Files that are open, protected, stored in the cloud or changed since the search are skipped, and the report says so.
- **No snake oil.** There is no registry cleaner, RAM booster or driver updater, on purpose.

![Confirmation before deleting](assets/screenshots/confirmation.png)

## Before you use it

- **Files from "Junk files" and "Browsers" are deleted permanently.** They do not go to the recycle bin.
- It is tested on **Windows 11 (64-bit)** with NTFS drives only. Windows 10 should work but has not been tried.
- Three areas (Windows temp folder, Windows error reports, blue screen dumps) need administrator rights and only work if the app is installed in `Program Files`. This part has automated tests but **has not been tried with a real Windows prompt yet**.
- The program is not signed, so Windows SmartScreen may warn you.
- As the license says: there is no warranty. Keep backups of files that matter to you.

## Getting started

You build the app yourself. You need:

1. [Rust](https://rustup.rs/) (the right version is installed automatically)
2. [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the workload "Desktop development with C++"

Then download this repository, open a terminal in its folder and run:

```powershell
cargo run --release
```

The finished program is `target\release\vincents-besen.exe`. It is a single file that runs on its own.

If you want the areas that need administrator rights, install it afterwards. This copies the program to `Program Files` and adds it to the start menu:

```powershell
tools\Install.cmd
tools\Install.cmd -Remove   # uninstalls it again
```

**Language:** The app follows the language of Windows. You can switch between English and German under *Settings*.

**Your data:** Settings, a short history (numbers only, no file names) and log files are in `%LOCALAPPDATA%\VincentsBesen`. Delete this folder if you want to remove everything.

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

To pass the program on, build it with `tools\Build-Release.ps1`. Otherwise it contains the name of your Windows user.

To try deleting without risk, let a development build work on an artificial drive:

```powershell
$env:BESEN_SANDBOX = "C:\some\empty\folder"
cargo run
```

## About this project

This app was **made with [Claude](https://claude.com/claude-code)**, the AI by Anthropic: I described what I wanted and made the decisions, Claude wrote the code, the tests and the texts.

It is my first public repository and a hobby. **There are no regular updates.** I work on it now and then when I have time, so answers to issues may take a while. You are welcome to fork it and build on it.

## License

[GNU General Public License, version 3](LICENSE) or later. The user interface uses [Slint](https://slint.dev/) under the GPL version 3.
