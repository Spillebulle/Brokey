//! Interpreters shown as their script. Never reads a script to run it.

use std::path::{Path, PathBuf};

const INTERPRETERS: &[&str] = &[
    "cmd",
    "powershell",
    "pwsh",
    "wscript",
    "cscript",
    "mshta",
    "sh",
    "bash",
    "zsh",
    "fish",
    "python",
    "python3",
    "perl",
    "node",
];

const SCRIPT_EXTENSIONS: &[&str] = &[
    "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "bat", "cmd", "sh", "bash",
    "zsh", "fish", "py", "pyw", "pl", "mjs", "cjs",
];

/// Arguments that make the next text a script of its own rather than a file.
const INLINE: &[&str] = &["-c", "-command", "-e", "-encodedcommand", "-eval", "-ec"];

pub(crate) fn file_stem(path: &str) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let lower = name.to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

/// Split text into words, honouring double and single quotes.
pub(crate) fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for c in text.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => current.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                started = true;
            }
            None if c.is_whitespace() => {
                if started || !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            None => current.push(c),
        }
    }
    if started || !current.is_empty() {
        out.push(current);
    }
    out
}

/// Whether a program is one of the interpreters shown as their script,
/// matched on the file stem without regard to case.
pub(crate) fn is_interpreter(program: &str) -> bool {
    INTERPRETERS.contains(&file_stem(program).as_str())
}

pub(crate) fn has_script_extension(word: &str) -> bool {
    word.rsplit_once('.')
        .is_some_and(|(_, ext)| SCRIPT_EXTENSIONS.contains(&ext.to_lowercase().as_str()))
}

/// The script file an interpreter's command line runs, when it runs one.
/// `bash -c 'echo hi'` runs text, not a file, so it answers `None`.
pub fn script_of(program: &Path, args: &[String]) -> Option<PathBuf> {
    let stem = file_stem(&program.to_string_lossy());
    if !INTERPRETERS.contains(&stem.as_str()) {
        return None;
    }
    // Interpreters whose `/x` words are flags rather than paths.
    let windows_flags = matches!(stem.as_str(), "cmd" | "wscript" | "cscript" | "mshta");
    // Those that take a script with no extension, as unix scripts have none.
    let unix_style = !matches!(
        stem.as_str(),
        "cmd" | "powershell" | "pwsh" | "wscript" | "cscript" | "mshta"
    );
    for word in words(&args.join(" ")) {
        let lower = word.to_lowercase();
        if INLINE.contains(&lower.as_str()) && stem != "cmd" {
            return None;
        }
        if lower.starts_with('-') || (windows_flags && lower.starts_with('/')) {
            continue;
        }
        let path_like = word.contains('/') || word.contains('\\');
        if has_script_extension(&word) || (unix_style && path_like) {
            return Some(PathBuf::from(word));
        }
    }
    None
}

/// The first 40 lines of a script, as text.
pub fn preview(text: &str) -> String {
    text.lines().take(40).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(program: &str, args: &[&str]) -> Option<PathBuf> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        script_of(Path::new(program), &args)
    }

    #[test]
    fn an_interpreter_is_shown_as_its_script() {
        let p = PathBuf::from;
        assert_eq!(
            of(
                "powershell.exe",
                &["-NoProfile", "-File", "\"C:\\x\\a.ps1\""]
            ),
            Some(p("C:\\x\\a.ps1"))
        );
        assert_eq!(
            of("wscript.exe", &["\"C:\\x\\a.vbs\""]),
            Some(p("C:\\x\\a.vbs"))
        );
        assert_eq!(of("cmd", &["/c", "C:\\x\\a.bat"]), Some(p("C:\\x\\a.bat")));
        assert_eq!(
            of(
                "C:\\Windows\\System32\\CMD.EXE",
                &["/c", "\"C:\\x y\\a.cmd\""]
            ),
            Some(p("C:\\x y\\a.cmd"))
        );
        assert_eq!(
            of("/usr/bin/python3", &["/opt/x/run"]),
            Some(p("/opt/x/run"))
        );
    }

    #[test]
    fn inline_text_and_ordinary_programs_have_no_script() {
        assert_eq!(of("bash", &["-c", "'echo", "hi'"]), None);
        assert_eq!(of("steam.exe", &["-silent"]), None);
        assert_eq!(of("powershell.exe", &["-Command", "C:\\x\\a.ps1"]), None);
        assert_eq!(of("cmd", &["/c", "C:\\x\\tool.exe"]), None);
    }

    #[test]
    fn a_preview_is_the_first_forty_lines() {
        let text: String = (1..=50).map(|n| format!("line {n}\r\n")).collect();
        let shown = preview(&text);
        assert_eq!(shown.lines().count(), 40);
        assert!(shown.ends_with("line 40"));
        assert_eq!(preview("one"), "one");
    }
}
