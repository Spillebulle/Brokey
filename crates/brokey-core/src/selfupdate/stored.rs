//! The downloaded setup program on the disk, and the one call that starts it.
//!
//! **Starting it is a process outside the Runner, and it is held narrow
//! here.** [`store`] takes a [`Checked`], which only `fetch` makes and only
//! out of bytes with GitHub's length and SHA-256; [`Stored`]'s fields are
//! private, so nothing else can be started through it; and the file is held
//! open from before it is read back until setup has read itself, in a way
//! that lets others read it and nobody write, rename or delete it. What is
//! started is started as the user, never elevated: setup asks Windows itself,
//! for the package in its own file (`crates/brokey/src/setup`).

use super::fetch::{Checked, LEFT_AS_IT_WAS};
use super::handover::Handover;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
use windows_sys::Win32::System::Threading::WaitForInputIdle;

/// How long Brokey waits for setup's window, or for setup to end without one,
/// before it closes anyway. Generous, because the file is new: Windows may
/// scan it before its first instruction runs, and a program that only says no
/// has taken more than two seconds to do it on a busy ARM64 machine.
const SETUP_OPENS: Duration = Duration::from_secs(15);

/// A setup program that was compared and is being held.
pub struct Stored {
    folder: PathBuf,
    file: PathBuf,
    /// Held, not used: while it is open nobody can change the file.
    held: Option<File>,
    /// Once it has been started the file belongs to the process running from
    /// it, and the next start of Brokey clears it away.
    started: bool,
}

/// Where downloaded setup programs go: a folder of Brokey's own, so clearing
/// it up touches nothing else.
pub fn folder() -> PathBuf {
    crate::system::Dirs::new().cache.join("updates")
}

/// Write a checked setup program into a new folder under `under`, and hold
/// it. `name` is the name it gets, which setup reads its version from.
pub fn store(checked: &Checked, name: &str, under: &Path) -> std::io::Result<Stored> {
    std::fs::create_dir_all(under)?;
    let folder = under.join(scratch_name());
    // Never `create_dir_all`: a folder that is there already was made by
    // somebody else, and is refused rather than written into.
    std::fs::create_dir(&folder)?;
    let file = folder.join(name);
    let mut stored = Stored {
        folder,
        file,
        held: None,
        started: false,
    };
    {
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&stored.file)?;
        out.write_all(checked.bytes())?;
        out.sync_all()?;
    }
    // Between closing it for writing and opening it again anybody could have
    // had it, so what counts is what is read through the handle that is kept.
    let mut held = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&stored.file)?;
    let mut back = Vec::with_capacity(checked.bytes().len());
    held.read_to_end(&mut back)?;
    held.rewind()?;
    if back != checked.bytes() {
        return Err(std::io::Error::other(
            "something else on this machine changed the file as it was written",
        ));
    }
    stored.held = Some(held);
    Ok(stored)
}

impl Stored {
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Start setup as the user, and wait until it has read its own file and
    /// drawn its window.
    ///
    /// `Err` is a sentence, and means Brokey must not close: nothing would
    /// carry the update on. That includes a setup program that started and
    /// was gone again at once.
    pub fn start(&mut self, handover: &Handover) -> Result<(), String> {
        let mut command = Command::new(&self.file);
        command.args(handover.arguments());
        // Windows looks for some programs and libraries in the current folder,
        // so setup gets one that no program of the user's can put a file in.
        // Nor is it Brokey's own folder, which is about to be replaced.
        let Some(system) = system_directory() else {
            return Err(format!(
                "Windows did not say where its System32 folder is, so Brokey did not start its \
                 setup program. {LEFT_AS_IT_WAS}"
            ));
        };
        command.current_dir(system);
        let mut setup = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                format!(
                    "Brokey could not start its setup program at {}: {e}. {LEFT_AS_IT_WAS}",
                    self.file.display()
                )
            })?;
        self.started = true;
        if let Some(code) = gone_already(&mut setup) {
            return Err(format!(
                "Brokey's setup program closed again at once, with code {code}. \
                 {LEFT_AS_IT_WAS}"
            ));
        }
        Ok(())
    }
}

/// Wait for setup's window, and answer with its exit code if it has ended.
fn gone_already(setup: &mut Child) -> Option<i32> {
    let limit = Instant::now() + SETUP_OPENS;
    // SAFETY: the handle is the live child's own, which `setup` keeps open
    // for longer than this call.
    let waited =
        unsafe { WaitForInputIdle(setup.as_raw_handle() as _, SETUP_OPENS.as_millis() as u32) };
    // 0 is the only answer that means its window is there. Any other comes at
    // once for a process that has none, one that is about to end among them,
    // so that one gets what is left of the time to do it.
    let until = if waited == 0 { Instant::now() } else { limit };
    loop {
        match setup.try_wait() {
            Ok(Some(status)) => return Some(status.code().unwrap_or(-1)),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            _ => return None,
        }
    }
}

impl Drop for Stored {
    /// An update nobody went through with leaves nothing behind.
    fn drop(&mut self) {
        self.held = None;
        if !self.started {
            let _ = std::fs::remove_file(&self.file);
            let _ = std::fs::remove_dir(&self.folder);
        }
    }
}

/// The System32 folder as Windows itself gives it. Not from an environment
/// variable, which whoever starts a program can choose, and without a guess
/// to fall back on: what is taken from it gets Administrator.
pub fn system_directory() -> Option<PathBuf> {
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut text = [0u16; 260];
    // SAFETY: a live buffer and its own length. The answer is the length
    // without the terminator, 0 for a failure, and more than the buffer holds
    // when it did not fit.
    let length = unsafe { GetSystemDirectoryW(text.as_mut_ptr(), text.len() as u32) } as usize;
    (length > 0 && length < text.len())
        .then(|| PathBuf::from(String::from_utf16_lossy(&text[..length])))
}

/// Clear away the setup programs of earlier updates. Called when the window
/// opens, which is the first moment one is known to have been used. The one
/// that has just started this Brokey may still be closing; its folder is
/// answered with the others that would not go, for a second try.
pub fn sweep(under: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(under) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|folder| std::fs::remove_dir_all(folder).is_err())
        .collect()
}

/// A folder name nobody can have chosen in advance: sixty-four bits from the
/// system's random source, and the clock after it so two runs cannot collide
/// even if that source failed. The process id is deliberately not in it: it
/// is short, reused, and can be worked out.
pub fn scratch_name() -> String {
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    let mut bytes = [0u8; 8];
    // SAFETY: a null algorithm handle is what `USE_SYSTEM_PREFERRED_RNG`
    // requires, and the buffer and its length describe `bytes`, which is
    // alive for the call. A non-zero status means nothing was written, which
    // is why the bytes are used only when it is zero.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    let random = if status == 0 {
        u64::from_le_bytes(bytes)
    } else {
        0
    };
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or(0);
    format!("{random:016x}-{nanos:x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selfupdate::fetch::tests_support::checked;

    const NAME: &str = "brokey-setup-0.2.0-x64.exe";

    #[test]
    fn nobody_can_swap_the_file_between_the_check_and_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let stored = store(&checked(b"the setup program"), NAME, dir.path()).unwrap();
        let file = stored.file().to_path_buf();
        assert_eq!(file.file_name().unwrap(), NAME);

        assert!(std::fs::write(&file, b"another").is_err(), "written over");
        assert!(std::fs::remove_file(&file).is_err(), "deleted");
        assert!(
            std::fs::rename(&file, dir.path().join("aside.exe")).is_err(),
            "moved aside"
        );
        let folder = file.parent().unwrap();
        assert!(
            std::fs::rename(folder, dir.path().join("aside")).is_err(),
            "its folder moved aside"
        );
        assert_eq!(
            std::fs::read(&file).unwrap(),
            b"the setup program",
            "and setup can still read itself"
        );
    }

    #[test]
    fn an_update_nobody_went_through_with_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let stored = store(&checked(b"x"), NAME, dir.path()).unwrap();
        drop(stored);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn two_downloads_never_share_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let a = store(&checked(b"a"), NAME, dir.path()).unwrap();
        let b = store(&checked(b"b"), NAME, dir.path()).unwrap();
        assert_ne!(a.file(), b.file());
    }

    /// The file is started while it is held, which Windows allows only
    /// because it is held for reading. A program of Windows' own stands in
    /// for setup: it ends at once, which is the second thing to notice.
    #[test]
    fn a_setup_program_that_is_gone_at_once_is_said_to_be() {
        let dir = tempfile::tempdir().unwrap();
        let where_exe = std::fs::read(r"C:\Windows\System32\where.exe").unwrap();
        let mut stored = store(&checked(&where_exe), NAME, dir.path()).unwrap();
        let handover = Handover {
            wait_for: Some(1),
            start: None,
        };
        // `where.exe` with a switch it does not know answers 2.
        let why = stored.start(&handover).unwrap_err();
        assert!(why.contains("closed again at once"), "{why}");
        assert!(why.contains(LEFT_AS_IT_WAS), "{why}");
    }

    #[test]
    fn a_file_windows_will_not_start_is_a_sentence() {
        let dir = tempfile::tempdir().unwrap();
        let mut stored = store(&checked(b"not a program"), NAME, dir.path()).unwrap();
        let why = stored.start(&Handover::default()).unwrap_err();
        assert!(why.starts_with("Brokey could not start"), "{why}");
        drop(stored);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_sweep_clears_earlier_updates_and_names_what_is_still_held() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("0123-4");
        std::fs::create_dir(&old).unwrap();
        std::fs::write(old.join(NAME), b"old").unwrap();
        let held = store(&checked(b"held"), NAME, dir.path()).unwrap();
        let left = sweep(dir.path());
        assert!(!old.exists());
        assert_eq!(left, vec![held.file().parent().unwrap().to_path_buf()]);
        assert!(sweep(&dir.path().join("not there")).is_empty());
    }

    #[test]
    fn a_folder_name_cannot_be_worked_out() {
        let halves: std::collections::HashSet<String> =
            (0..8).map(|_| scratch_name()[..16].to_string()).collect();
        assert_eq!(halves.len(), 8, "eight names, eight random halves");
        assert!(!halves.contains("0000000000000000"));
    }
}
