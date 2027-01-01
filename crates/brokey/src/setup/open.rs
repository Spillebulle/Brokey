//! Who still has Brokey open: the process setup was told to wait for, and
//! anything else that is running from the files about to be replaced.
//!
//! The second is the Restart Manager's question, the one Windows Installer
//! asks itself. It is only asked here, never acted on: nothing in Brokey
//! closes a program somebody is using.

use super::wide_null;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS, WAIT_TIMEOUT};
use windows_sys::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
    RmStartSession,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, WaitForSingleObject,
};

/// A process that was running when it was looked up, held by a handle, so a
/// number Windows gives to another process later cannot be mistaken for it.
pub struct Other(OwnedHandle);

impl Other {
    /// The Brokey with this process id. `None` when it has gone already, or
    /// when the number belongs to something that is not a `brokey.exe` by
    /// now.
    pub fn brokey(pid: u32) -> Option<Other> {
        let other = Other::any(pid)?;
        other
            .image()
            .and_then(|path| path.file_name().map(|n| n.to_os_string()))
            .is_some_and(|name| name.eq_ignore_ascii_case("brokey.exe"))
            .then_some(other)
    }

    fn any(pid: u32) -> Option<Other> {
        // SAFETY: takes a plain number and answers null for a process that is
        // not there or may not be opened.
        let handle = unsafe {
            OpenProcess(
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                pid,
            )
        };
        // SAFETY: a handle that is not null is ours alone, and this is what
        // closes it.
        (!handle.is_null())
            .then(|| Other(unsafe { OwnedHandle::from_raw_handle(handle as RawHandle) }))
    }

    fn image(&self) -> Option<PathBuf> {
        let mut text = vec![0u16; 32 * 1024];
        let mut length = text.len() as u32;
        // SAFETY: a live handle opened with the right this needs, and a
        // buffer whose length is the one given.
        let read = unsafe {
            QueryFullProcessImageNameW(
                self.0.as_raw_handle() as _,
                PROCESS_NAME_WIN32,
                text.as_mut_ptr(),
                &mut length,
            )
        };
        (read != 0).then(|| PathBuf::from(String::from_utf16_lossy(&text[..length as usize])))
    }

    pub fn is_running(&self) -> bool {
        // SAFETY: a live handle opened for waiting; no time to wait makes it
        // a question.
        unsafe { WaitForSingleObject(self.0.as_raw_handle() as _, 0) == WAIT_TIMEOUT }
    }
}

/// Whether any process, of any user, is running from one of these files or
/// has it open.
///
/// `false` when Windows cannot say. Windows Installer then finds out for
/// itself and the install says what it answered; a question that failed is no
/// reason to wait for ever.
pub fn any_in_use(files: &[PathBuf]) -> bool {
    let there: Vec<&Path> = files
        .iter()
        .map(PathBuf::as_path)
        .filter(|f| f.is_file())
        .collect();
    if there.is_empty() {
        return false;
    }
    users_of(&there).unwrap_or_else(|code| {
        log::warn!("could not ask who has Brokey's files open: error {code}");
        false
    })
}

fn users_of(files: &[&Path]) -> Result<bool, u32> {
    /// Ends the session whichever way the questions below go.
    struct Session(u32);
    impl Drop for Session {
        fn drop(&mut self) {
            // SAFETY: a session this process started and has not ended.
            unsafe { RmEndSession(self.0) };
        }
    }

    let mut handle = 0u32;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: the key's buffer is the documented length with its terminator.
    let started = unsafe { RmStartSession(&mut handle, 0, key.as_mut_ptr()) };
    if started != ERROR_SUCCESS {
        return Err(started);
    }
    let session = Session(handle);

    let names: Vec<Vec<u16>> = files
        .iter()
        .map(|f| wide_null(&f.display().to_string()))
        .collect();
    let pointers: Vec<*const u16> = names.iter().map(|n| n.as_ptr()).collect();
    // SAFETY: as many pointers as the count says, each to a terminated string
    // that `names` keeps alive; the two lists that are not used are empty.
    let registered = unsafe {
        RmRegisterResources(
            session.0,
            pointers.len() as u32,
            pointers.as_ptr(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
        )
    };
    if registered != ERROR_SUCCESS {
        return Err(registered);
    }

    let (mut needed, mut room, mut reasons) = (0u32, 1u32, 0u32);
    let mut first: RM_PROCESS_INFO = Default::default();
    // SAFETY: room for one answer is given and said. Whether there is one is
    // the whole question, so "there are more" is an answer too.
    let listed = unsafe { RmGetList(session.0, &mut needed, &mut room, &mut first, &mut reasons) };
    match listed {
        ERROR_SUCCESS => Ok(room > 0),
        ERROR_MORE_DATA => Ok(true),
        other => Err(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Command, Stdio};

    /// A program running from `folder` under `name`: a copy of Windows' own
    /// `ping`, which waits quietly for a minute. Ended when it goes.
    struct Running(Child);

    impl Running {
        fn from(folder: &Path, name: &str) -> (Running, PathBuf) {
            let file = folder.join(name);
            std::fs::copy(r"C:\Windows\System32\PING.EXE", &file).unwrap();
            let child = Command::new(&file)
                .args(["-n", "60", "127.0.0.1"])
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            (Running(child), file)
        }
        fn end(mut self) {
            self.0.kill().unwrap();
            self.0.wait().unwrap();
        }
    }

    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn scratch() -> PathBuf {
        let folder = std::env::temp_dir().join(format!(
            "brokey-open-{}",
            brokey_core::selfupdate::stored::scratch_name()
        ));
        std::fs::create_dir(&folder).unwrap();
        folder
    }

    #[test]
    fn a_file_is_in_use_while_a_program_runs_from_it() {
        let folder = scratch();
        let (running, file) = Running::from(&folder, "brokey-helper.exe");
        let files = [folder.join("brokey.exe"), file];
        assert!(any_in_use(&files));
        running.end();
        assert!(!any_in_use(&files));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn files_that_are_not_there_are_not_in_use() {
        assert!(!any_in_use(&[]));
        assert!(!any_in_use(&[PathBuf::from(
            r"C:\no such folder\brokey.exe"
        )]));
    }

    #[test]
    fn the_brokey_that_started_setup_is_waited_for_and_no_other_program_is() {
        let folder = scratch();
        let (running, _) = Running::from(&folder, "brokey.exe");
        let pid = running.0.id();
        let brokey = Other::brokey(pid).expect("it is running");
        assert!(brokey.is_running());
        running.end();
        assert!(!brokey.is_running());

        // The number now belongs to nobody, or to another program.
        let (another, _) = Running::from(&folder, "another.exe");
        assert!(Other::brokey(another.0.id()).is_none());
        another.end();
        let _ = std::fs::remove_dir_all(folder);
    }
}
