//! Finds the program in a command line.

use std::path::{Component, Path, PathBuf};

/// Programs that belong to Windows and only run something else, given in their arguments. Their
/// signature says nothing about that.
const HOSTS: [&str; 12] = [
    "cmd",
    "conhost",
    "cscript",
    "explorer",
    "forfiles",
    "mshta",
    "msiexec",
    "powershell",
    "pwsh",
    "regsvr32",
    "rundll32",
    "wscript",
];

pub(super) fn is_host(program: &Path) -> bool {
    let name = program.file_stem().unwrap_or_default();
    HOSTS.iter().any(|host| name.eq_ignore_ascii_case(host))
}

/// The program that Windows would start. `exists` looks for files, `folders` are searched for
/// names without a path. The result does not need to exist.
pub(crate) fn program(
    command: &str,
    folders: &[PathBuf],
    exists: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        let name = rest.split('"').next().unwrap_or_default();
        return locate(name, folders, exists).or_else(|| absolute(name));
    }
    // Without quotes, `C:\My Programs\a.exe -b` is ambiguous. Windows tries the shortest first.
    let ends = command.match_indices(' ').map(|(i, _)| i);
    for end in ends.chain([command.len()]) {
        if let Some(found) = locate(&command[..end], folders, exists) {
            return Some(found);
        }
    }
    let end = command.to_ascii_lowercase().find(".exe").map(|i| i + 4);
    let end = end.or_else(|| command.find(' ')).unwrap_or(command.len());
    absolute(&command[..end])
}

fn absolute(name: &str) -> Option<PathBuf> {
    Some(PathBuf::from(name)).filter(|path| path.is_absolute())
}

fn locate(name: &str, folders: &[PathBuf], exists: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    let path = Path::new(name);
    let bare = matches!(
        path.components().collect::<Vec<_>>()[..],
        [Component::Normal(_)]
    );
    let places: Vec<PathBuf> = if path.is_absolute() {
        vec![path.to_owned()]
    } else if bare {
        folders.iter().map(|folder| folder.join(name)).collect()
    } else {
        vec![]
    };
    places.into_iter().find_map(|place| {
        if exists(&place) {
            return Some(place);
        }
        let mut with_extension = place.into_os_string();
        with_extension.push(".exe");
        let with_extension = PathBuf::from(with_extension);
        exists(&with_extension).then_some(with_extension)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(command: &str, files: &[&str]) -> Option<String> {
        let exists = |path: &Path| files.iter().any(|file| Path::new(file) == path);
        let folders = [PathBuf::from(r"C:\Windows\System32")];
        program(command, &folders, &exists).map(|p| p.to_str().unwrap().to_owned())
    }

    #[test]
    fn finds_the_program() {
        let app = r"C:\My Programs\a.exe";
        let cases = [
            (r#""C:\My Programs\a.exe" --x "y z""#, Some(app)),
            (r"C:\My Programs\a.exe -b", Some(app)),
            (r"  C:\My Programs\a -b", Some(app)),
            // An existing shorter file wins, as in Windows.
            (r"C:\Tools x.exe", Some(r"C:\Tools.exe")),
            (
                "rundll32 x.dll,Start",
                Some(r"C:\Windows\System32\rundll32.exe"),
            ),
            // Not there, but still recognizable.
            (r#""C:\gone\b.exe" -x"#, Some(r"C:\gone\b.exe")),
            (r"C:\gone away\B.EXE -x", Some(r"C:\gone away\B.EXE")),
            (r"\\server\share\c.exe -x", Some(r"\\server\share\c.exe")),
            (r"..\a.exe", None),
            ("unknown -x", None),
            ("", None),
            ("\"", None),
        ];
        let files = [app, r"C:\Tools.exe", r"C:\Windows\System32\rundll32.exe"];
        for (command, expected) in cases {
            assert_eq!(find(command, &files).as_deref(), expected, "{command}");
        }
    }

    #[test]
    fn hosts_are_recognized() {
        assert!(is_host(Path::new(r"C:\Windows\System32\RunDll32.exe")));
        assert!(!is_host(Path::new(r"C:\Programs\Steam\steam.exe")));
    }
}
