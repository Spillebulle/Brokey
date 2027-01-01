//! The setup executable: Brokey's own binary with an MSI on the end of it.
//!
//! A copy with no package on the end of it is an ordinary Brokey and runs as
//! one. A copy that carries a package installs, and it installs whether it
//! was double-clicked with no command line at all or started with
//! `--install`: what decides is the payload, not the argument, because a
//! double-clicked file gets no argument. See [`payload::carried_by`]. It
//! lifts the MSI back out of its own file and installs it through a window of
//! Brokey's own, so somebody installing Brokey for the first time sees Brokey
//! rather than Windows Installer.

pub mod payload;

#[cfg(windows)]
mod open;
pub mod steps;
#[cfg(windows)]
mod window;

#[cfg(windows)]
use brokey_core::selfupdate::handover::Handover;
#[cfg(windows)]
use std::path::{Path, PathBuf};
#[cfg(windows)]
use steps::{Ended, Purpose, Step};
#[cfg(windows)]
use window::Reporter;

/// The name the package gives the program, and its folder under Program
/// Files. `packaging/check.sh` holds both to `packaging/windows/brokey.wxs`.
#[cfg(windows)]
const PROGRAM: &str = "brokey.exe";
#[cfg(windows)]
const INSTALL_FOLDER: &str = "Brokey";

/// A first install: `--install`, or a double click. Lifts the MSI out of this
/// file, puts it somewhere msiexec can read, and runs it while the window says
/// what is happening. Answers the exit code: 0 when Brokey is installed.
#[cfg(windows)]
pub fn install() -> i32 {
    run(Purpose::Install, Handover::default())
}

/// `--install-update`: the same for a Brokey that is closing to be replaced.
/// Nobody presses anything, and the new version is started at the end.
#[cfg(windows)]
pub fn update(handover: Handover) -> i32 {
    run(Purpose::Update, handover)
}

/// Both of them.
///
/// The version comes from this file's own stem, so
/// `brokey-setup-0.1.5-x64.exe` says "Install Brokey 0.1.5" at the top of
/// the window and a renamed copy says whatever it was renamed to. That is
/// the caller's business and it is documented rather than prevented: the
/// file in front of the user is the one they should be told about.
///
/// **The image is read here, before the window opens, and never again.**
/// Windows keeps a running executable open with `FILE_SHARE_DELETE`, so the
/// file at `current_exe()` can be renamed aside and replaced by anything
/// running as this user. Reading it when the button is pressed would leave a
/// gap as long as somebody takes to read a window, and whatever was dropped in
/// during it would be the MSI that got the administrator prompt. Reading it
/// once, before anything is drawn, puts the whole of the window's life behind
/// the read; the bytes then travel to the worker thread by value and nothing
/// touches that path again. An update is closed at the front as well: the
/// Brokey that started this holds the file it compared until this window is
/// there (`selfupdate::stored`).
#[cfg(windows)]
fn run(purpose: Purpose, handover: Handover) -> i32 {
    let executable = std::env::current_exe();
    let version = match &executable {
        Ok(path) => version_in(path),
        // The version is only a label, so a machine that will not say where
        // its own executable is gets the one this was built as rather than a
        // window with a gap in its title. The install below reports the real
        // failure a moment later.
        Err(_) => env!("CARGO_PKG_VERSION").to_string(),
    };

    let last = match own_image(executable) {
        Err(sentence) => window::report(purpose, &version, Step::Failed(sentence)),
        // A copy carrying no package has nothing to offer, so it says so from
        // the moment the window opens rather than after a button press. This
        // is the real read rather than the sixteen-byte probe, because the
        // bytes are already here.
        Ok(image) if payload::read(&image).is_none() => {
            window::report(purpose, &version, Step::Failed(NO_PACKAGE.to_string()))
        }
        Ok(image) => {
            let job = Job {
                purpose,
                version: version.clone(),
                // Looked up at once, while it is certainly the Brokey that
                // started this.
                first: handover.wait_for.and_then(open::Other::brokey),
                program: program_path(handover.start, std::env::var_os("ProgramFiles")),
            };
            window::show(
                purpose,
                &version,
                std::sync::Arc::new(move |reporter| job.run(&image, reporter)),
            )
        }
    };

    // Said twice on purpose. `brokey --install` is a text-mode run, so it has
    // taken the console of the terminal that started it, and that terminal
    // should be told what happened as well as the window. A double-click from
    // Explorer takes no console and these two lines reach nobody, which is
    // what the window is there for. `main.rs` and `console.rs` say how.
    let sentence = last.line();
    if matches!(last, Step::Installed(_) | Step::Finished) {
        println!("{sentence}");
        0
    } else {
        eprintln!("{sentence}");
        1
    }
}

/// Where Brokey is, or will be: what the closing Brokey said, and otherwise
/// where the package puts it.
#[cfg(windows)]
fn program_path(said: Option<PathBuf>, program_files: Option<std::ffi::OsString>) -> PathBuf {
    said.unwrap_or_else(|| {
        PathBuf::from(program_files.unwrap_or_else(|| r"C:\Program Files".into()))
            .join(INSTALL_FOLDER)
            .join(PROGRAM)
    })
}

/// One run of setup, which Try again runs again.
#[cfg(windows)]
struct Job {
    purpose: Purpose,
    version: String,
    /// The Brokey that started this, while it is still closing.
    first: Option<open::Other>,
    /// The `brokey.exe` being replaced, and started afterwards.
    program: PathBuf,
}

#[cfg(windows)]
impl Job {
    /// Wait, install, start. Answers the step the window ends on.
    fn run(&self, image: &[u8], reporter: &Reporter) -> Step {
        let files = [
            self.program.clone(),
            self.program.with_file_name("brokey-helper.exe"),
        ];
        let free = steps::wait_until_free(
            || self.first.as_ref().is_some_and(open::Other::is_running),
            || open::any_in_use(&files),
            || reporter.given_up(),
            |step| reporter.say(step),
            std::thread::sleep,
        );
        // Asked of the same switch Cancel turns, so a press that came in
        // after the last look still counts.
        if !free || !reporter.go_ahead() {
            return Step::Failed(GIVEN_UP.to_string());
        }
        reporter.say(Step::AskingPermission);
        match install_from(image, &self.version, reporter) {
            Ended::Not(why) => steps::failure(&why, self.purpose, self.program.is_file()),
            Ended::Installed { restart } => self.installed(restart, reporter),
        }
    }

    fn installed(&self, restart: bool, reporter: &Reporter) -> Step {
        let version = &self.version;
        if restart {
            return Step::Installed(format!(
                "Brokey {version} is installed. Windows asked for a restart to finish putting it \
                 in place, so restart when it suits you."
            ));
        }
        if self.purpose == Purpose::Install {
            return Step::Installed(format!(
                "Brokey {version} is installed. It is in the Start menu."
            ));
        }
        reporter.say(Step::Starting);
        // Through Explorer, like every application Brokey opens: it starts at
        // the user's own level whatever level this is running at, so an
        // elevated setup never leaves an elevated Brokey behind.
        let brokey = brokey_core::launch::Launch::Shortcut(self.program.clone());
        match crate::commands::logic::start(&brokey) {
            Ok(()) => Step::Finished,
            // The package went in, and that is what was asked for. Calling it
            // a failure would send somebody looking for a fault.
            Err(why) => {
                log::warn!("installed, but Brokey was not started: {why}");
                Step::Installed(format!(
                    "Brokey {version} is installed. Start it from the Start menu."
                ))
            }
        }
    }
}

/// The button a failed update has. Explorer hands the address to the browser
/// at the user's own level. By its full path: a bare name is looked for beside
/// setup first, and setup lies in the folder downloads land in.
#[cfg(windows)]
fn open_releases_page() {
    let page = brokey_core::selfupdate::RELEASES_PAGE;
    let explorer = brokey_core::launch::explorer_program();
    if let Err(e) = std::process::Command::new(explorer).arg(page).spawn() {
        log::warn!("could not open {page}: {e}");
    }
}

/// What the window answers when the wait for Brokey was given up.
#[cfg(windows)]
const GIVEN_UP: &str = "Nothing was installed. Brokey is still the version you had.";

/// This process's own executable, as bytes.
///
/// `Err` is the sentence to show. The two failures it reports are a machine
/// that will not say where its own image is, which does not happen, and one
/// that will not let this process read it, which happens when a setup
/// executable is run straight out of an archive viewer or off a share that
/// has gone away.
#[cfg(windows)]
fn own_image(executable: std::io::Result<PathBuf>) -> Result<Vec<u8>, String> {
    let path = executable.map_err(|e| {
        format!(
            "Brokey could not find its own file, so it has nothing to unpack: {e}. \
             Run the setup executable from a folder you can read."
        )
    })?;
    std::fs::read(&path).map_err(|e| {
        format!(
            "Brokey could not read {}: {e}. Copy the setup executable somewhere you can read \
             it, such as your Downloads folder, and run it again.",
            path.display()
        )
    })
}

/// The install itself, over the bytes [`run`] already read.
///
/// A function of the image, which is what lets the test reach the "carries no
/// installer" answer with a handful of invented bytes and no file, no staging
/// and no msiexec anywhere near it.
#[cfg(windows)]
fn install_from(image: &[u8], version: &str, reporter: &Reporter) -> Ended {
    match staging::stage(image, version) {
        // `staged` takes its own folder away when it goes out of scope, so
        // every path out of here leaves the same nothing behind.
        Ok(Some(staged)) => run_installer(&staged, version, reporter),
        Ok(None) => Ended::Not(NO_PACKAGE.to_string()),
        Err(e) => Ended::Not(format!(
            "Brokey could not put the installer in a folder of its own under {}: {e}. \
             Check that the folder exists, that you can write to it, and that there is room \
             on the drive it is on.",
            std::env::temp_dir().display()
        )),
    }
}

/// The ordinary answer for a plain `brokey.exe`, which carries nothing and is
/// the file most copies of Brokey are. Not a failure of Brokey's and not a
/// panic: a sentence saying which file does have the installer in it.
#[cfg(windows)]
const NO_PACKAGE: &str = "This copy of Brokey carries no installer, so there is nothing to \
                          unpack. The file that does is the one named \
                          brokey-setup-<version>-<architecture>.exe, from the releases page.";

/// The version to say, read off this file's own stem.
///
/// `brokey-setup-0.1.4-x64.exe` gives "0.1.4": the first dash-separated part
/// that begins with a digit, which neither `brokey` nor `setup` nor `x64` nor
/// `arm64` does. A stem holding no version at all, which is what renaming the
/// file to `installer.exe` leaves, falls back to the version this binary was
/// built as, because a title with no version in it would be worse than one
/// that is a release behind.
#[cfg(windows)]
fn version_in(executable: &Path) -> String {
    executable
        .file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(version_from_stem)
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
}

/// [`version_in`]'s rule, over the stem alone, so it can be tested without a
/// file on the disk.
#[cfg(windows)]
fn version_from_stem(stem: &str) -> Option<String> {
    stem.split('-')
        .find(|part| part.starts_with(|c: char| c.is_ascii_digit()))
        .map(str::to_string)
}

/// Putting the package somewhere msiexec can read it, and keeping it there
/// unchanged until msiexec has.
///
/// **A module rather than three loose functions, because the narrowing is the
/// point.** [`Staged`]'s fields are private to this module, so nothing else in
/// `setup` can build one; [`stage`] takes an executable image and lifts the
/// package out of it with `payload::read` rather than accepting bytes from
/// anywhere; and [`run_installer`](super::run_installer), the one call in
/// Brokey outside `transaction/elevate/` that raises an administrator prompt,
/// takes a `Staged` rather than a path. Put together, the only thing that call
/// can be reached with is a file this process wrote out of an executable
/// image, and `install` reads that image from `current_exe()` before the
/// window opens.
#[cfg(windows)]
mod staging {
    use std::path::{Path, PathBuf};

    use super::payload;
    use brokey_core::selfupdate::stored::scratch_name;

    /// A package written out of an executable image, and the folder it is
    /// alone in.
    pub(super) struct Staged<'a> {
        /// The folder made for this run alone, and taken away again on the
        /// way out.
        folder: PathBuf,
        /// The package inside it, which is what msiexec is given.
        file: PathBuf,
        /// The bytes that were written, still in memory from the read of
        /// `current_exe()` they were lifted out of. [`still_the_package`]
        /// compares the file with these, so the two cannot drift apart.
        package: &'a [u8],
    }

    impl Staged<'_> {
        /// The package's path, for the command line msiexec is given.
        pub(super) fn file(&self) -> &Path {
            &self.file
        }
    }

    impl Drop for Staged<'_> {
        /// Takes the folder away whichever way the install went, including
        /// the paths that return early.
        ///
        /// Best effort: Windows Installer keeps its own copy of a package it
        /// has accepted, so nothing needs this one once the wait has
        /// returned, and a file left behind in a temporary folder is untidy
        /// rather than a failure. It is not worth overriding an outcome the
        /// user needs to read.
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.file);
            let _ = std::fs::remove_dir(&self.folder);
        }
    }

    /// Lifts the package out of `image` and writes it where msiexec can read
    /// it. `Ok(None)` when the image carries no package, which is every
    /// ordinary `brokey.exe`.
    ///
    /// **Why the folder is made this carefully.** The user's temporary
    /// directory is writable by the user, and what is written into it here is
    /// about to be opened by a process running as Administrator. A
    /// predictable path could be created in advance, as a junction pointing
    /// somewhere else, by anything already running as this user; the package
    /// would then be written through it and could be swapped for another
    /// before msiexec opened it, and the swapped one would install as
    /// Administrator. UAC is not a security boundary and the attacker in that
    /// story is already the user, but a guessable staging path for an
    /// elevated install is the shape of thing that ends up in an advisory, so
    /// it is closed rather than argued about.
    ///
    /// Three things close it, and the first is the one that does the work:
    ///
    /// 1. `create_dir`, never `create_dir_all`. A folder that is already
    ///    there is an error rather than a welcome, so a pre-created junction
    ///    is refused.
    /// 2. An unguessable name, so nobody is in a position to have created it.
    /// 3. [`still_the_package`], run immediately before the file is elevated,
    ///    which is what closes the gap between writing it and handing it
    ///    over.
    pub(super) fn stage<'a>(image: &'a [u8], version: &str) -> std::io::Result<Option<Staged<'a>>> {
        let Some(package) = payload::read(image) else {
            return Ok(None);
        };
        let folder = std::env::temp_dir().join(format!("brokey-setup-{}", scratch_name()));
        std::fs::create_dir(&folder)?;
        let file = folder.join(format!("brokey-{version}.msi"));
        // Built before the write, not after, so a write that fails still
        // leaves a `Staged` to drop and the empty folder goes with it. A disk
        // that filled up is exactly when that matters, and it is exactly what
        // the sentence the caller shows is about.
        let staged = Staged {
            folder,
            file,
            package,
        };
        std::fs::write(&staged.file, package)?;
        Ok(Some(staged))
    }

    /// The staged package, compared and held: while this exists the file can
    /// be read by others and not written, renamed or deleted.
    pub(super) struct Held {
        _file: std::fs::File,
    }

    /// Whether the staged file is still, byte for byte, the package that was
    /// lifted out of the image and written a moment ago; and from then on, it
    /// stays that.
    ///
    /// **This is what keeps the exception in `CLAUDE.md` narrow.** The one
    /// place in Brokey outside `transaction/elevate/` that raises an
    /// administrator prompt is `run_installer`, and the only thing it is
    /// allowed to raise it for is a file this process wrote out of its own
    /// image. Prose cannot hold that; this can, because a file that has
    /// changed is refused and nothing is elevated.
    ///
    /// **The comparison is made through the handle that is kept.** The prompt
    /// can stand for minutes, and a file that was compared and closed again
    /// could be swapped for all of them.
    ///
    /// `Err` carries the sentence to show, already worded for whoever is
    /// reading the window.
    pub(super) fn still_the_package(staged: &Staged<'_>) -> Result<Held, String> {
        use std::io::Read;
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

        let mut on_disk = Vec::with_capacity(staged.package.len());
        let read = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&staged.file)
            .and_then(|mut file| file.read_to_end(&mut on_disk).map(|_| file));
        match read {
            Ok(file) if on_disk == staged.package => Ok(Held { _file: file }),
            Ok(_) => Err(format!(
                "The installer at {} is not the one Brokey wrote there a moment ago, so it \
                 was not run and nothing was installed. Something else on this machine \
                 changed the file.",
                staged.file.display()
            )),
            Err(e) => Err(format!(
                "Brokey could not read back the installer it had just written to {}: {e}. \
                 Nothing was installed.",
                staged.file.display()
            )),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// An executable image carrying a package, which is the only thing
        /// [`stage`] accepts: there is no way in this module or out of it to
        /// stage bytes that did not come out of one.
        fn image(package: &[u8]) -> Vec<u8> {
            payload::append(b"MZ this stands in for the setup executable", package)
        }

        /// **Nothing but the package written out of the image is elevated.**
        ///
        /// The administrator prompt in `run_installer` is the one elevation
        /// call site outside `transaction/elevate/`, and what keeps that
        /// exception from widening is that the file is checked against the
        /// bytes in hand a moment before the prompt. This is that check, with
        /// a real staged file and a real substitution, and it runs nothing:
        /// `still_the_package` reads a file and compares bytes, and the
        /// refusal it answers is returned before `ShellExecuteExW` is
        /// reached.
        #[test]
        fn a_staged_package_that_changed_is_never_elevated() {
            let package: Vec<u8> = (0..4096u32).map(|i| (i % 251) as u8).collect();
            let carrier = image(&package);
            let staged = stage(&carrier, "0.0.0-test")
                .expect("the package is staged")
                .expect("the image carries one");
            let held = still_the_package(&staged).expect("the file as written must be accepted");

            // While it is held it is the file that was compared, and msiexec
            // can read it all the same.
            assert!(std::fs::read(staged.file()).is_ok());
            assert!(std::fs::write(staged.file(), b"swapped").is_err());
            assert!(std::fs::remove_file(staged.file()).is_err());
            let aside = staged.file().with_extension("old");
            assert!(std::fs::rename(staged.file(), aside).is_err());
            drop(held);

            // What an attacker swapping the file in the gap would leave
            // behind.
            std::fs::write(staged.file(), b"a different installer entirely").expect("the swap");
            let refused = still_the_package(&staged)
                .err()
                .expect("a changed file must be refused");
            assert!(
                refused.contains("is not the one Brokey wrote there a moment ago"),
                "the sentence says what happened: {refused}"
            );
            assert!(refused.contains("nothing was installed"));

            // A truncation is a change too, and so is a file that has gone.
            std::fs::write(staged.file(), &package[..package.len() - 1]).expect("the truncation");
            assert!(still_the_package(&staged).is_err());
            std::fs::remove_file(staged.file()).expect("the removal");
            assert!(still_the_package(&staged).is_err());

            let folder = staged.folder.clone();
            drop(staged);
            assert!(
                !folder.exists(),
                "the staging folder is taken away whichever way the install went"
            );
        }

        /// An image with no package stages nothing at all, which is every
        /// ordinary `brokey.exe`.
        #[test]
        fn an_image_with_no_package_stages_nothing() {
            let staged = stage(b"MZ an ordinary program", "0.0.0-test").expect("no error");
            assert!(staged.is_none());
        }

        /// **The staging folder is this run's alone.** A name anybody could
        /// work out ahead of the run could be created first, as a junction,
        /// and the package written through it; [`stage`] uses `create_dir`, so
        /// a folder that is already there is refused, and the name carries
        /// enough of the system's own randomness that nobody is in a position
        /// to have made one.
        #[test]
        fn two_runs_never_stage_into_the_same_folder() {
            let image = image(b"pretend this is a package");
            let first = stage(&image, "0.0.0-test")
                .expect("the first")
                .expect("one");
            let second = stage(&image, "0.0.0-test")
                .expect("the second")
                .expect("one");
            assert_ne!(first.folder, second.folder);
        }
    }
}

#[cfg(windows)]
use staging::{Staged, still_the_package};

/// Runs `msiexec /i <package> /qn /norestart` with one administrator prompt,
/// and waits for it to finish.
///
/// **There is no log, and that is deliberate.** `/l*v <file>` would have an
/// elevated process write to a path in a folder the user's own programs can
/// write, where one of them could have put a link to a file it may not touch.
/// That is more than this exception was given for. msiexec's exit code comes
/// back here, and its reasons are in the Application event log, which is
/// where a failure sends the reader.
///
/// **`/norestart` is not decoration.** A silent install that wants a restart
/// makes one, without a word and without asking. With the switch it says so
/// in its exit code instead, and the window says it to the user.
///
/// **Why the prompt is raised here rather than left to Windows Installer.**
/// `packaging/windows/brokey.wxs` declares `Scope="perMachine"`, so the
/// install writes to Program Files and needs administrator rights. Windows
/// Installer asks for them itself when it is showing an interface, but `/qn`
/// is the mode in which it shows none, and in that mode it cannot ask: a
/// silent per-machine install started without those rights stops at 1925 and
/// installs nothing. The alternative, a basic interface, would ask by putting
/// Windows Installer's own progress dialog on the screen in front of the
/// window this module exists to draw. So the prompt is raised once, here, for
/// the one process that needs it.
///
/// **Why this is not the elevation call site `CLAUDE.md` forbids.** That rule
/// is about the application: Brokey's window builds plans and `brokey-helper`
/// runs the privileged steps, so the window never holds administrator rights.
/// None of that is available here. `brokey-helper` is one of the files this
/// package is on its way to putting on the machine, so it cannot be what
/// installs it, and the Brokey opened after an update is opened by Explorer
/// with the user's own token, never by this process. What is elevated here is
/// msiexec, for as long as msiexec runs, and nothing else. An update changes
/// nothing about that: what Brokey downloads is this setup program, which is
/// started as the user and elevates the package in its own file.
///
/// **And it is narrow by construction, not by promise.** It takes a
/// [`Staged`], whose fields only `staging` can fill and only out of an
/// executable image, and it checks with [`still_the_package`] immediately
/// before the call that the file is byte for byte what was written, and keeps
/// it open, so that nobody can change it, until msiexec has ended. The image
/// itself came from `current_exe()` in [`run`], before the window opened.
/// A file that is not that gets no prompt.
#[cfg(windows)]
fn run_installer(staged: &Staged<'_>, version: &str, reporter: &Reporter) -> Ended {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use windows_sys::Win32::Foundation::ERROR_CANCELLED;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, INFINITE, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
        ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    // Last thing before the prompt, and deliberately the last thing: the
    // shorter the gap between this and `ShellExecuteExW`, the less there is
    // to slip through it.
    // Held until msiexec has ended, which is the end of this function.
    let _held = match still_the_package(staged) {
        Ok(held) => held,
        Err(sentence) => return Ended::Not(sentence),
    };

    let Some(msiexec) = msiexec_path() else {
        return Ended::Not(
            "Windows did not say where its System32 folder is, so Windows Installer could not \
             be started."
                .to_string(),
        );
    };
    let file = wide_null(&msiexec.display().to_string());
    let verb = wide_null("runas");
    // The path is quoted because the user's temporary folder sits under their
    // profile, and profile names have spaces in them more often than not.
    let parameters = wide_null(&parameters(staged.file()));

    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        // `NOCLOSEPROCESS` so `hProcess` comes back to wait on; `FLAG_NO_UI`
        // so a failure to start msiexec at all is reported in the sentence
        // below rather than by a native Windows error dialog Brokey did not
        // write and cannot style; `NOASYNC` because this runs on the window's
        // worker thread, which has no message loop of its own, and
        // `ShellExecuteEx` is documented to need it there so that it finishes
        // its work before returning rather than leaving it to a thread that
        // will never pump.
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: parameters.as_ptr(),
        // Nothing to show: `/qn` means msiexec draws no interface, and this
        // window is the interface.
        nShow: SW_HIDE,
        // The question belongs to this window, so it comes up in front of it
        // rather than as a flashing button on the taskbar.
        hwnd: reporter.window(),
        ..Default::default()
    };

    // SAFETY: `info` is a fully initialised `SHELLEXECUTEINFOW` whose three
    // string pointers (`file`, `verb`, `parameters`) are all still alive in
    // bindings above this call, so none of them is dangling.
    let started = unsafe { ShellExecuteExW(&mut info) };
    if started == 0 {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_CANCELLED as i32) {
            return Ended::Not(steps::DECLINED.to_string());
        }
        return Ended::Not(format!(
            "Brokey could not start Windows Installer at {}: {error}.",
            msiexec.display()
        ));
    }

    // `hProcess` is documented to be null when `ShellExecuteEx` succeeded
    // without starting a process, which a verb handled by an already running
    // instance can do. `OwnedHandle` is a niche type whose valid range
    // excludes zero, so building one out of a null handle would be undefined
    // behaviour rather than an error found later. Checked, therefore, rather
    // than assumed.
    if info.hProcess.is_null() {
        return Ended::Not(
            "Windows did not start Windows Installer and did not say why, so nothing was \
             installed."
                .to_string(),
        );
    }

    // SAFETY: `ShellExecuteExW` succeeded above with `SEE_MASK_NOCLOSEPROCESS`
    // set, and `hProcess` has just been checked to be non-null, so it is a
    // real process handle this call now owns exclusively. Owning it here is
    // what closes it.
    let process = unsafe { OwnedHandle::from_raw_handle(info.hProcess as RawHandle) };

    // The question has been answered with yes.
    reporter.say(Step::Installing);

    // SAFETY: `process` owns a live process handle for the whole of this call,
    // and `INFINITE` is the documented "wait until it exits" value. The wait
    // is bounded by msiexec exiting, which it does whether the install
    // succeeds, fails, or is stopped. Not bounded by anything else: an msiexec
    // that hangs hangs this with it, and Task Manager is then the way out. A
    // timeout was considered and rejected, because there is no length of time
    // after which abandoning a half-finished per-machine install is the better
    // answer.
    unsafe { WaitForSingleObject(process.as_raw_handle() as _, INFINITE) };

    let mut code: u32 = 0;
    // SAFETY: the same live handle, and `code` is a `u32` this call fills.
    // `ShellExecuteExW` opened the handle with the access this query needs,
    // and the process has exited, so what comes back is the real exit code
    // rather than the still-running placeholder.
    let read = unsafe { GetExitCodeProcess(process.as_raw_handle() as _, &mut code) };
    if read == 0 {
        return Ended::Not(format!(
            "Windows Installer finished but Brokey could not read what it answered: {}. \
             Look in Add or remove programs to see whether Brokey {version} is there.",
            std::io::Error::last_os_error()
        ));
    }
    steps::ended(code)
}

/// Windows' own msiexec, by its full path.
///
/// **Never by its bare name.** Windows looks for a bare name in the current
/// folder first, and setup's is as a rule the one it was downloaded to, where
/// any program of the user's can put an `msiexec.exe` of its own. That one
/// would then be what the permission prompt is for.
#[cfg(windows)]
fn msiexec_path() -> Option<PathBuf> {
    Some(brokey_core::selfupdate::stored::system_directory()?.join("msiexec.exe"))
}

/// msiexec's command line.
///
/// **A path is quoted and a switch never is.** The user's temporary folder is
/// under their profile, and profile names have spaces in them more often than
/// not; and msiexec reads its own command line and does not know a switch in
/// quotes. Umber quoted both once, and its setup stood still behind a usage
/// dialog nobody could see.
#[cfg(windows)]
fn parameters(package: &Path) -> String {
    format!("/i \"{}\" /qn /norestart", package.display())
}

/// Encodes a Rust string as a null-terminated UTF-16 buffer, the form every
/// wide Win32 entry point in this subsystem expects.
///
/// Here rather than in each module that calls Win32, because [`window`] and
/// [`open`] want the same thing and two copies of a function this short is how
/// two copies come to differ.
#[cfg(windows)]
fn wide_null(s: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// **The ordinary case, and the only test that goes near the install
    /// path.** An image with no payload is every `brokey.exe` on every
    /// machine, so the answer has to be a sentence rather than a panic.
    ///
    /// The bytes this is given hold no magic, so `staging::stage` answers
    /// `Ok(None)` and the run stops there. Nothing below it is reached: no
    /// folder is made, no package is written, msiexec is never started, no
    /// prompt appears and nothing is installed. That is the whole reason
    /// `install_from` is a function of the image rather than the inside of
    /// `install`.
    #[test]
    fn a_copy_with_no_package_says_so_and_installs_nothing() {
        let reporter = Reporter::to_nobody();
        let ended = install_from(b"MZ this is an ordinary program", "0.1.4", &reporter);
        assert_eq!(ended, Ended::Not(NO_PACKAGE.to_string()));
        assert!(
            NO_PACKAGE.contains("brokey-setup-"),
            "the sentence names the file that does carry the installer"
        );
    }

    #[test]
    fn what_is_elevated_is_windows_own_msiexec_by_its_full_path() {
        let path = msiexec_path().expect("Windows knows where it is");
        assert!(path.is_absolute() && path.is_file(), "{}", path.display());
        assert!(path.ends_with(r"System32\msiexec.exe") || path.ends_with(r"system32\msiexec.exe"));
    }

    #[test]
    fn a_path_is_quoted_and_a_switch_never_is() {
        assert_eq!(
            parameters(Path::new(r"C:\Users\Some One\Temp\brokey-0.2.0.msi")),
            r#"/i "C:\Users\Some One\Temp\brokey-0.2.0.msi" /qn /norestart"#
        );
    }

    #[test]
    fn brokey_is_started_from_where_it_was_or_where_the_package_puts_it() {
        let moved = PathBuf::from(r"D:\Apps\Brokey\brokey.exe");
        assert_eq!(
            program_path(Some(moved.clone()), Some(r"C:\Program Files".into())),
            moved
        );
        assert_eq!(
            program_path(None, Some(r"E:\Programs".into())),
            PathBuf::from(r"E:\Programs\Brokey\brokey.exe")
        );
    }

    /// The title is read off the file in front of the user, so a release
    /// renamed after it was downloaded says what it was renamed to.
    #[test]
    fn the_version_comes_off_the_file_name() {
        assert_eq!(
            version_from_stem("brokey-setup-0.1.4-x64"),
            Some("0.1.4".to_string())
        );
        assert_eq!(
            version_from_stem("brokey-setup-1.2.3-rc1-arm64"),
            Some("1.2.3".to_string())
        );
        // Neither an architecture nor a word is a version.
        assert_eq!(version_from_stem("brokey-setup-x64"), None);
        assert_eq!(version_from_stem("installer"), None);
        // A stem with no version falls back to what this binary was built as,
        // rather than leaving the title with no version in it at all.
        assert_eq!(
            version_in(Path::new(r"C:\Users\someone\Downloads\installer.exe")),
            env!("CARGO_PKG_VERSION")
        );
    }
}
