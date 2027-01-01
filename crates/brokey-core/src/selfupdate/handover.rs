//! What Brokey tells its own setup program when it starts one: the one
//! statement of the switch, written by the Brokey that is closing and read by
//! the setup program of a **later** version.
//!
//! ```text
//! brokey-setup-0.1.13-x64.exe --install-update --wait-for 4242 --start "C:\Program Files\Brokey\brokey.exe"
//! ```
//!
//! **This format is for ever.** The writer is whatever version somebody has
//! and the reader is whatever version is newest, so a name that is changed
//! here breaks the update of every copy already installed. That is why it is
//! names and values rather than positions: a later version may write more,
//! and a reader skips a name it does not know and does without one that is
//! missing. Add a name; never rename one, never change what one means.
//! `the_switch_is_spelt_as_every_installed_brokey_spells_it` holds it.

use std::ffi::OsString;
use std::path::PathBuf;

/// The switch that makes a setup program an update rather than a first
/// install: it starts at once instead of waiting for a button.
pub const FLAG: &str = "--install-update";
/// The process to wait for before anything is touched: the Brokey that
/// started setup and is closing.
const WAIT_FOR: &str = "--wait-for";
/// The `brokey.exe` to start once the new version is in place.
const START: &str = "--start";

/// What the switch carries. Both may be missing: setup then waits for nobody
/// by number and starts Brokey from where the package puts it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Handover {
    pub wait_for: Option<u32>,
    pub start: Option<PathBuf>,
}

impl Handover {
    /// The command line, for the setup program.
    pub fn arguments(&self) -> Vec<OsString> {
        let mut args = vec![OsString::from(FLAG)];
        if let Some(pid) = self.wait_for {
            args.push(WAIT_FOR.into());
            args.push(pid.to_string().into());
        }
        if let Some(path) = &self.start {
            args.push(START.into());
            args.push(path.clone().into_os_string());
        }
        args
    }

    /// Read a command line, without the program's own name. `None` when it
    /// does not begin with [`FLAG`].
    pub fn parse(args: &[String]) -> Option<Handover> {
        if args.first().map(String::as_str) != Some(FLAG) {
            return None;
        }
        let mut out = Handover::default();
        let mut rest = args[1..].iter().peekable();
        while let Some(name) = rest.next() {
            if name != WAIT_FOR && name != START {
                // A later version's name, or its value. Not ours to refuse.
                continue;
            }
            // A name with no value is followed by another name or nothing.
            let Some(value) = rest.next_if(|v| !v.starts_with("--")) else {
                continue;
            };
            if name == WAIT_FOR {
                out.wait_for = value.parse().ok();
            } else if is_a_brokey(value) {
                out.start = Some(PathBuf::from(value));
            }
        }
        Some(out)
    }
}

/// Whether a path names a `brokey.exe` on a drive of this machine.
///
/// Setup starts what this names, as the user, so it is held to the one thing
/// it is for. Read as text rather than as a `Path`, so the rule is tested on
/// a machine whose paths look different.
fn is_a_brokey(path: &str) -> bool {
    let bytes = path.as_bytes();
    let on_a_drive = bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    let name = path.rsplit(['\\', '/']).next().unwrap_or_default();
    on_a_drive && name.eq_ignore_ascii_case("brokey.exe") && !path.contains(['"', '\0'])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    const EXE: &str = r"C:\Program Files\Brokey\brokey.exe";

    /// Written out as literals on both sides, not through the constants: a
    /// constant that changed would change the test with it, and the copies
    /// already installed would go on writing the old word.
    #[test]
    fn the_switch_is_spelt_as_every_installed_brokey_spells_it() {
        let handover = Handover {
            wait_for: Some(4242),
            start: Some(PathBuf::from(EXE)),
        };
        let written: Vec<String> = handover
            .arguments()
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect();
        let pinned = args(&["--install-update", "--wait-for", "4242", "--start", EXE]);
        assert_eq!(written, pinned);
        assert_eq!(Handover::parse(&pinned), Some(handover));
    }

    #[test]
    fn a_name_from_a_later_version_is_skipped_with_its_value() {
        let read = Handover::parse(&args(&[
            "--install-update",
            "--channel",
            "steady",
            "--start",
            EXE,
            "--quiet",
            "--wait-for",
            "7",
        ]))
        .unwrap();
        assert_eq!(read.wait_for, Some(7));
        assert_eq!(read.start, Some(PathBuf::from(EXE)));
    }

    #[test]
    fn what_is_missing_or_unreadable_is_done_without() {
        assert_eq!(
            Handover::parse(&args(&["--install-update"])),
            Some(Handover::default())
        );
        for odd in [
            &["--install-update", "--wait-for", "soon"][..],
            &["--install-update", "--wait-for"],
            &["--install-update", "--start"],
            &["--install-update", "--wait-for", "--start"],
        ] {
            assert_eq!(
                Handover::parse(&args(odd)),
                Some(Handover::default()),
                "{odd:?}"
            );
        }
        // A name with no value does not swallow the name after it.
        let read =
            Handover::parse(&args(&["--install-update", "--wait-for", "--start", EXE])).unwrap();
        assert_eq!(read.start, Some(PathBuf::from(EXE)));
    }

    #[test]
    fn any_other_command_line_is_not_an_update() {
        for other in [
            &[][..],
            &["--install"],
            &["search", "--install-update"],
            &["--wait-for", "7"],
        ] {
            assert_eq!(Handover::parse(&args(other)), None, "{other:?}");
        }
    }

    /// Setup starts what this names, so it names a Brokey or nothing.
    #[test]
    fn only_a_brokey_on_a_drive_is_started_afterwards() {
        for refused in [
            r"C:\Windows\System32\cmd.exe",
            r"brokey.exe",
            r"..\brokey.exe",
            r"\\server\share\brokey.exe",
            r"C:\Program Files\Brokey\brokey.exe.bat",
            "C:\\x\" & calc \"\\brokey.exe",
            "https://example.org/brokey.exe",
        ] {
            let read = Handover::parse(&args(&["--install-update", "--start", refused])).unwrap();
            assert_eq!(read.start, None, "{refused}");
        }
        let moved = r"D:\Apps\Brokey\Brokey.exe";
        let read = Handover::parse(&args(&["--install-update", "--start", moved])).unwrap();
        assert_eq!(read.start, Some(PathBuf::from(moved)));
    }
}
