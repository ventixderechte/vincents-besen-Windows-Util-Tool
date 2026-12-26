//! Reasons to look at a startup entry more closely. None of them proves anything, and an entry
//! without one is not proven to be harmless.

use super::command;
use crate::{disk::FileType, win::signature::Signature};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Concern {
    /// There is a signature that Windows does not trust.
    BrokenSignature,
    /// Not signed and in a folder for temporary files, where programs are not installed.
    Temporary,
    /// Looks like a document, for example `letter.pdf.exe`.
    Disguised,
    /// PowerShell gets its command in a form that nobody can read.
    HiddenCommand,
}

/// `temporary` are the folders for temporary files.
pub(super) fn concerns(
    program: &Path,
    signature: &Signature,
    arguments: &str,
    temporary: &[PathBuf],
) -> Vec<Concern> {
    let mut found = vec![];
    if *signature == Signature::Untrusted {
        found.push(Concern::BrokenSignature);
    }
    if *signature == Signature::Unsigned && temporary.iter().any(|folder| is_in(program, folder)) {
        found.push(Concern::Temporary);
    }
    if is_disguised(program) {
        found.push(Concern::Disguised);
    }
    if command::is_host(program) && hides_command(arguments) {
        found.push(Concern::HiddenCommand);
    }
    found
}

fn is_in(path: &Path, folder: &Path) -> bool {
    let mut parts = path.components();
    folder.components().all(|expected| {
        parts
            .next()
            .is_some_and(|part| part.as_os_str().eq_ignore_ascii_case(expected.as_os_str()))
    })
}

fn is_disguised(program: &Path) -> bool {
    let kind = program.file_stem().and_then(FileType::of);
    matches!(
        kind,
        Some(FileType::Document | FileType::Picture | FileType::Video | FileType::Music)
    )
}

/// Whether PowerShell, which may itself be started by another helper, gets an encoded command.
/// <https://learn.microsoft.com/powershell/module/microsoft.powershell.core/about/about_powershell_exe>
fn hides_command(command: &str) -> bool {
    let mut in_powershell = false;
    for word in command.split([' ', '\t', '"', '\'']) {
        let word = word.to_lowercase();
        let name = word.rsplit(['\\', '/']).next().unwrap_or_default();
        let name = name.strip_suffix(".exe").unwrap_or(name);
        if matches!(name, "powershell" | "pwsh") {
            in_powershell = true;
            continue;
        }
        let Some(option) = word.strip_prefix(['-', '/', '–', '—', '―']) else {
            continue;
        };
        if !in_powershell || option.is_empty() {
            continue;
        }
        if option == "ec" || "encodedcommand".starts_with(option) {
            return true;
        }
        // Everything after these belongs to the script.
        if "command".starts_with(option) || "file".starts_with(option) {
            in_powershell = false;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe";

    fn judge(program: &str, signature: Signature, command: &str) -> Vec<Concern> {
        let temporary = [PathBuf::from(r"C:\Users\Test\AppData\Local\Temp")];
        concerns(Path::new(program), &signature, command, &temporary)
    }

    #[test]
    fn a_missing_signature_alone_is_no_reason() {
        assert_eq!(judge(r"C:\Tools\a.exe", Signature::Unsigned, ""), []);
        let valid = Signature::Valid("Somebody".into());
        assert_eq!(judge(r"C:\Tools\a.exe", valid, ""), []);
        assert_eq!(judge(r"C:\Tools\a.exe", Signature::Missing, ""), []);
        assert_eq!(
            judge(r"C:\Tools\a.exe", Signature::Untrusted, ""),
            [Concern::BrokenSignature]
        );
    }

    #[test]
    fn unsigned_programs_do_not_belong_in_temporary_folders() {
        let inside = r"c:\users\test\appdata\local\TEMP\x\a.exe";
        assert_eq!(judge(inside, Signature::Unsigned, ""), [Concern::Temporary]);
        assert_eq!(judge(inside, Signature::Valid("A".into()), ""), []);
        let beside = r"C:\Users\Test\AppData\Local\Temporary\a.exe";
        assert_eq!(judge(beside, Signature::Unsigned, ""), []);
    }

    #[test]
    fn a_program_that_looks_like_a_document() {
        for (name, expected) in [
            ("Rechnung.pdf.exe", true),
            ("Urlaub.JPG.scr", true),
            ("Update.exe", false),
            ("com.example.app.exe", false),
            ("Tool 2.1.exe", false),
        ] {
            assert_eq!(is_disguised(Path::new(name)), expected, "{name}");
        }
    }

    #[test]
    fn encoded_commands_are_recognized() {
        for (command, expected) in [
            ("powershell.exe -EncodedCommand AAAA", true),
            ("PowerShell -w hidden -enc AAAA", true),
            ("powershell /e AAAA", true),
            ("cmd /c \"pwsh -ec AAAA\"", true),
            ("powershell -ExecutionPolicy Bypass -File C:\\a.ps1", false),
            ("powershell -File C:\\a.ps1 -e AAAA", false),
            ("powershell - ", false),
            ("cmd /e /c a.bat", false),
            ("", false),
        ] {
            assert_eq!(hides_command(command), expected, "{command}");
        }
        let valid = || Signature::Valid("Microsoft Windows".into());
        let command = "powershell -enc AAAA";
        assert_eq!(judge(HOST, valid(), command), [Concern::HiddenCommand]);
        // Another program may use the same words for something else.
        assert_eq!(judge(r"C:\Tools\a.exe", valid(), command), []);
    }
}
