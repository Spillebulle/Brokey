//! The small window the setup executable draws while it installs or updates
//! Brokey. What it says and which buttons it has is `steps.rs`; this file
//! draws that and nothing else.
//!
//! Declared `#[cfg(windows)]` in `mod.rs`, so nothing here is compiled
//! anywhere else and no line of it needs its own attribute.
//!
//! **Why this is hand-written Win32 and GDI.** Brokey's own window is a
//! WebView, and an installer that needs WebView2 in order to paint depends on
//! the machine already having the component it may be there to deliver. The
//! sibling projects are no help either: Muster's installer window is egui and
//! Umber's splash is softbuffer and winit, and each would be a dependency
//! tree pulled into Brokey for one window that appears once in a machine's
//! life. `user32` and `gdi32` are already linked into every Windows binary.
//!
//! **What it draws.** A header strip with the heading and a hairline under it,
//! a sentence, a quieter one under that where one helps, a progress track
//! while something is going on, and the buttons. The track is empty while
//! Windows Installer runs because msiexec run with `/qn` reports nothing this
//! process can read: no percentage, no step, nothing but its exit code when it
//! has finished. Drawing a bar that filled would be drawing a measurement
//! nobody took. That is the same rule the application follows for
//! `Event::Progress`, which is `Option<f32>` for this reason, and it is in
//! `CLAUDE.md` as a standing invariant.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateFontW, CreateRoundRectRgn, CreateSolidBrush, DEFAULT_CHARSET,
    DEFAULT_PITCH, DT_CALCRECT, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_TOP, DT_VCENTER,
    DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, EndPaint, FF_DONTCARE, FillRect, FrameRgn,
    GetDC, GetDeviceCaps, GetStockObject, GetTextExtentPoint32W, HDC, HFONT, InvalidateRect,
    LOGPIXELSX, NULL_PEN, OUT_TT_PRECIS, PAINTSTRUCT, ReleaseDC, RoundRect, SRCCOPY, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_SYSTEM_AWARE, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE, VK_RETURN, VK_SHIFT,
    VK_SPACE, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRect, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, GWLP_USERDATA, GetClientRect, GetMessageW, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowRect, IDC_ARROW, IDI_APPLICATION, LoadCursorW, LoadIconW, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNORMAL,
    SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, WM_APP, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WNDCLASSW, WS_CAPTION, WS_MINIMIZEBOX, WS_OVERLAPPED,
    WS_SYSMENU,
};

use super::steps::{Act, Button, Purpose, Step};
use super::wide_null;
use crate::settings::{self, Settings, Theme};

/// The window's own message, posted by the working thread when a step is
/// waiting in [`Shared::inbox`].
///
/// `WM_APP` and above are reserved for an application's own messages, so
/// this cannot collide with anything Windows sends.
const STEP_READY: u32 = WM_APP + 1;

/// The pointer has left the window. windows-sys keeps it in
/// `Win32::UI::Controls`, which is a whole feature for one number.
const WM_MOUSELEAVE: u32 = 0x02A3;

/// The palette, as the browser would compute it.
///
/// These are the two themes of `frontend/src/tokens.css`. The neutrals are its
/// OKLCH values converted to sRGB by the arithmetic in `tools/make-art.py`.
/// The accent is not derived at all: Brokey sets `--accent-fixed: #D42B48`,
/// the one exception the style guide allows for a brand colour that must
/// match exactly, so the hex here is that hex rather than the output of a
/// formula. `tools/make-art.py` prints the accent it used on every run
/// (`accent #D42B48`), which is how a change is noticed here: the printed hex
/// stops matching [`ACCENT`].
///
/// **They are literals rather than read at runtime, and that is not
/// laziness.** This window paints before Brokey is installed. There is no
/// `tokens.css` on the machine to read, no WebView to evaluate `oklch()`, and
/// a GDI device context has no notion of a stylesheet. The alternative to
/// literals is not a token lookup, it is an OKLCH-to-sRGB conversion written
/// a third time, in Rust, for a few colours that change about once a project.
/// The tokens each came from are named beside them so a change can be carried
/// across by hand and seen to have been.
#[derive(Clone, Copy)]
struct Palette {
    /// `--chrome`, the header strip.
    chrome: COLORREF,
    /// `--window`, the body behind everything below the hairline.
    window: COLORREF,
    /// `--line`, the hairline, and `--rail`, the progress track. One value in
    /// `tokens.css` as well as here.
    line: COLORREF,
    /// `--text-strong`, the heading.
    text_strong: COLORREF,
    /// `--text`, the sentence, and the label of a button that is not filled.
    text: COLORREF,
    /// `--text-muted`, the quieter sentence.
    muted: COLORREF,
    /// `--control` and `--control-hover`, a button that is not the main one.
    control: COLORREF,
    control_hover: COLORREF,
    /// `--accent-dim`, the main button while it is held down. Derived from
    /// `--accent-h` at 18, where the accent itself is not.
    accent_dim: COLORREF,
}

const DARK: Palette = Palette {
    chrome: rgb(0x17, 0x18, 0x1A),
    window: rgb(0x11, 0x12, 0x14),
    line: rgb(0x26, 0x28, 0x2B),
    text_strong: rgb(0xE6, 0xE7, 0xE9),
    text: rgb(0xC9, 0xCB, 0xCE),
    muted: rgb(0x9A, 0x9D, 0xA2),
    control: rgb(0x1F, 0x20, 0x23),
    control_hover: rgb(0x26, 0x28, 0x2B),
    accent_dim: rgb(0x73, 0x46, 0x48),
};

const LIGHT: Palette = Palette {
    chrome: rgb(0xF7, 0xF5, 0xF1),
    window: rgb(0xEF, 0xEC, 0xE7),
    line: rgb(0xDE, 0xDA, 0xD3),
    text_strong: rgb(0x3A, 0x38, 0x36),
    text: rgb(0x3A, 0x38, 0x36),
    muted: rgb(0x6D, 0x6A, 0x66),
    control: rgb(0xEA, 0xE7, 0xE1),
    control_hover: rgb(0xE0, 0xDC, 0xD5),
    accent_dim: rgb(0xD1, 0xB2, 0xB2),
};

/// `--accent`, the main button's fill and the filled part of the track:
/// `--accent-fixed` in `tokens.css`, the same in both themes.
const ACCENT: COLORREF = rgb(0xD4, 0x2B, 0x48);
/// `--accent-ink`, text on an accent fill. White rather than the house
/// near-black, because the near-black reads 3.78:1 on this red and white
/// reads 4.95:1. That is `--accent-ink-fixed` in `tokens.css`.
const ACCENT_INK: COLORREF = rgb(0xFF, 0xFF, 0xFF);

/// Whether the window is drawn dark: what the user chose in Brokey, which an
/// update finds in the settings file, and otherwise what Windows wears.
fn is_dark() -> bool {
    match Settings::load_from(&settings::path()).theme {
        Theme::Dark => true,
        Theme::Light => false,
        Theme::System => !windows_is_light(),
    }
}

/// `AppsUseLightTheme`, which Windows 10 and later keep per user. Dark, which
/// is how this window always was, on a machine that does not say.
fn windows_is_light() -> bool {
    let key = wide_null(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide_null("AppsUseLightTheme");
    let mut value = 0u32;
    let mut bytes = std::mem::size_of::<u32>() as u32;
    // SAFETY: both names are terminated and alive for the call, and the
    // buffer is a live `u32` whose size is the one given.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut bytes,
        )
    };
    read == 0 && value == 1
}

/// A `COLORREF` is `0x00BBGGRR`, which is the reverse of the order a hex
/// colour is written in, so it is built here rather than typed backwards.
const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as COLORREF) | ((g as COLORREF) << 8) | ((b as COLORREF) << 16)
}

/// The layout, in the same units `tokens.css` uses, scaled to the screen's
/// dots per inch when the window is built.
mod size {
    /// The client area. Wide enough for a sentence at two lines and no wider:
    /// this window asks one question and then reports one answer.
    ///
    /// `HEIGHT` is the **smallest** the window is ever drawn at, not the only
    /// one. `fit_to` measures the sentence that is up and grows the window to
    /// hold it, because the sentences are not all one length: the longest
    /// carries a path out of the user's own profile and an error string from
    /// Windows, and neither is known when the window is made.
    pub const WIDTH: i32 = 440;
    pub const HEIGHT: i32 = 230;
    /// `--s5`, the margin everything is set in from.
    pub const MARGIN: i32 = 24;
    /// The header strip carrying the title, with the hairline under it.
    pub const HEADER: i32 = 56;
    /// `--text-page`, the title's size, and `--text-body` for the sentence.
    pub const TITLE_TEXT: i32 = 15;
    pub const BODY_TEXT: i32 = 12;
    /// `--text-control`, rounded to a whole pixel: GDI has no half sizes.
    pub const BUTTON_TEXT: i32 = 12;
    /// Where the sentence begins. How far it runs is measured rather than
    /// declared: see `fit_to`.
    pub const LINE_TOP: i32 = HEADER + 20;
    /// `--s4`, the air between the sentence, the track and the buttons.
    pub const GAP: i32 = 16;
    /// `--s2`, between the sentence and the quieter one, and between buttons.
    pub const SMALL_GAP: i32 = 8;
    /// The progress track: 3 px, per the style guide's §7.18.
    pub const TRACK: i32 = 3;
    /// A button: 26 high, radius 5, 12 px of padding each side of its
    /// label, and never narrower than this whatever the label is.
    pub const BUTTON_HEIGHT: i32 = 26;
    pub const BUTTON_RADIUS: i32 = 5;
    pub const BUTTON_PADDING: i32 = 12;
    pub const BUTTON_MIN: i32 = 88;
}

/// What the work does: everything from the wait to the last step, said
/// through the [`Reporter`]. Run again by Try again, which is why it is not
/// used up by being called.
pub type Work = Arc<dyn Fn(&Reporter) -> Step + Send + Sync>;

/// Whether the work may still be given up. Cancel and the install both ask
/// for the change out of `WAITING`, and only one of them can have it: an
/// install cannot begin after Cancel was pressed, and Cancel does nothing
/// after an install has begun.
const WAITING: u8 = 0;
const GIVEN_UP: u8 = 1;
const GONE_AHEAD: u8 = 2;

/// What the window and the working thread share.
struct Shared {
    /// The window, as a number, or 0 when there is none to tell.
    window: AtomicUsize,
    inbox: Mutex<VecDeque<Step>>,
    permit: AtomicU8,
}

/// The working thread's end: it says how far it has got and asks whether it
/// may go on.
#[derive(Clone)]
pub struct Reporter(Arc<Shared>);

impl Reporter {
    /// One nobody listens to: for a machine that would not draw the window,
    /// and for tests.
    pub fn to_nobody() -> Reporter {
        Reporter(Arc::new(Shared {
            window: AtomicUsize::new(0),
            inbox: Mutex::new(VecDeque::new()),
            permit: AtomicU8::new(WAITING),
        }))
    }

    /// Puts a step on the window.
    pub fn say(&self, step: Step) {
        let window = self.window();
        if window.is_null() {
            return;
        }
        self.0
            .inbox
            .lock()
            .unwrap_or_else(|held| held.into_inner())
            .push_back(step);
        // SAFETY: posting is allowed from any thread, and the window is still
        // there: it may not be closed while a step that holds work is up,
        // which is from before this thread began until its last word.
        unsafe { PostMessageW(window, STEP_READY, 0, 0) };
    }

    /// Whether Cancel was pressed while that was still possible.
    pub fn given_up(&self) -> bool {
        self.0.permit.load(Ordering::SeqCst) == GIVEN_UP
    }

    /// Asked once, right before anything is changed. `false` when Cancel came
    /// first, and after `true` it cannot come any more.
    pub fn go_ahead(&self) -> bool {
        self.turn(GONE_AHEAD)
    }

    fn give_up(&self) -> bool {
        self.turn(GIVEN_UP)
    }

    fn turn(&self, to: u8) -> bool {
        self.0
            .permit
            .compare_exchange(WAITING, to, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    /// The window, for the question Windows asks on its behalf.
    pub fn window(&self) -> HWND {
        self.0.window.load(Ordering::SeqCst) as HWND
    }
}

/// Everything the window proc needs, reached through `GWLP_USERDATA`.
struct State {
    purpose: Purpose,
    heading: String,
    step: Step,
    /// Where the buttons were last painted, which is what a click is tested
    /// against. Empty until the first paint, so a click that somehow arrives
    /// before the window has drawn itself lands on nothing.
    rects: Vec<RECT>,
    pressed: Option<usize>,
    hovered: Option<usize>,
    /// The button Enter presses. The main one, or none: a stray Enter meant
    /// for another program must not cancel an update.
    focused: Option<usize>,
    /// Whether the focus is drawn, which is from the first Tab on.
    ring: bool,
    /// The window was asked to close while it was waiting, so it goes as soon
    /// as the work has let go.
    closing: bool,
    /// Screen dots per `tokens.css` pixel.
    scale: f32,
    palette: Palette,
    /// `None` for a window that only reports.
    work: Option<Work>,
    reporter: Reporter,
}

impl State {
    /// A `tokens.css` pixel in screen pixels.
    fn px(&self, n: i32) -> i32 {
        scaled(n, self.scale)
    }

    /// The step's buttons, without Try again where there is nothing to try:
    /// a window that only reports has no work.
    fn buttons(&self) -> Vec<Button> {
        let mut buttons = self.step.buttons();
        buttons.retain(|b| b.act != Act::Again || self.work.is_some());
        buttons
    }

    /// Puts a step up, with nothing held over from the buttons before it.
    fn show(&mut self, step: Step) {
        self.step = step;
        self.rects.clear();
        self.pressed = None;
        self.hovered = None;
        self.focused = self.buttons().iter().position(|b| b.primary);
    }
}

/// A `tokens.css` pixel in screen pixels, at a scale given rather than held.
///
/// [`State::px`] is this with the state's own scale. The two places that have
/// a scale and no state, [`create_window`] and [`fit_to`], call it directly
/// rather than each writing the arithmetic out again.
fn scaled(n: i32, scale: f32) -> i32 {
    (n as f32 * scale).round() as i32
}

/// How tall the window's content wants to be for sentences that are
/// `text_height` screen pixels tall together.
///
/// **This is the one statement of the layout below the header**, and it is
/// one statement because it used to be two. [`fit_to`] works downward from
/// the top of the client area to decide how tall the window has to be, and
/// [`draw`] works upward from the bottom of whatever height it got to place
/// the same run of things, and the only thing keeping the two in step was a
/// comment saying they had to be. The stack is the sentence's own top, the
/// sentences, a gap, the track, a gap, the buttons and the margin.
///
/// Pure, and tested without a window, a device context or a message loop.
/// The track takes at least one pixel because [`draw`] always draws at least
/// one: a rail that is not there reads differently from an empty one.
fn content_height(scale: f32, text_height: i32) -> i32 {
    scaled(size::LINE_TOP, scale)
        + text_height
        + scaled(size::GAP, scale)
        + scaled(size::TRACK, scale).max(1)
        + scaled(size::GAP, scale)
        + scaled(size::BUTTON_HEIGHT, scale)
        + scaled(size::MARGIN, scale)
}

/// What the window answers when it is closed before the install was started.
const NOT_STARTED: &str =
    "Nothing was installed. Run the setup executable again when you want to install Brokey.";

/// What the window answers when its message loop stopped rather than the
/// window being closed.
///
/// `GetMessageW` answering an error is not something that happens in
/// practice. If it did, the window would be gone while an install that had
/// started was still running inside an elevated msiexec this process can
/// neither stop nor wait for, so "nothing was installed" would be a guess and
/// as likely wrong as right. The staged package is left behind in that case
/// too, because `main` ends the process without the worker thread ever
/// reaching the end of `install_from`.
const LOOP_FAILED: &str = "Brokey stopped drawing this window before Windows Installer had \
                           finished, so it cannot say whether Brokey was installed. Look in \
                           Add or remove programs, and run the setup executable again if \
                           Brokey is not listed there.";

/// What the window says when the work panicked.
const BROKE: &str = "Brokey stopped while it was installing, so it may not be installed. Look in \
                     Add or remove programs, and run the setup executable again if Brokey is \
                     not listed there.";

/// Draws the window, runs `work` behind it, and answers the step it ended on.
/// A first install waits for its button; an update begins at once.
///
/// **If the window cannot be built, `work` still runs.** A machine that will
/// not register a window class or create a window is a strange machine, but
/// somebody on it is still trying to install Brokey, and refusing to install
/// because the picture of the install would not paint is the wrong way round.
/// In that case there is no button to press, so the install simply starts.
pub fn show(purpose: Purpose, version: &str, work: Work) -> Step {
    let state = State {
        work: Some(Arc::clone(&work)),
        ..blank(purpose, version, Step::Ready)
    };
    open(&purpose.caption(), state).unwrap_or_else(|| work(&Reporter::to_nobody()))
}

/// Draws the same window over an answer that is already known, with a Close
/// button and nothing to start.
///
/// A copy of Brokey that carries no package cannot install anything, and an
/// Install button that answered "there is nothing to install" would be
/// offering something the file never had. So the answer is on the window from
/// the moment it opens.
pub fn report(purpose: Purpose, version: &str, answer: Step) -> Step {
    let state = blank(purpose, version, answer.clone());
    // With no window to read it in, the sentence goes back to the caller all
    // the same, which prints it.
    open(&purpose.caption(), state).unwrap_or(answer)
}

/// The fields every state starts with, whichever way the window was opened.
fn blank(purpose: Purpose, version: &str, step: Step) -> State {
    let mut state = State {
        purpose,
        heading: purpose.heading(version),
        step: Step::Ready,
        rects: Vec::new(),
        pressed: None,
        hovered: None,
        focused: None,
        ring: false,
        closing: false,
        scale: screen_scale(),
        palette: if is_dark() { DARK } else { LIGHT },
        work: None,
        reporter: Reporter::to_nobody(),
    };
    state.show(step);
    state
}

/// Opens the window and runs it until it is closed.
///
/// `None` for a machine that would not register a window class or would not
/// create a window. The caller decides what to do without one.
fn open(caption: &str, mut state: State) -> Option<Step> {
    register_class()?;
    let scale = state.scale;
    let dark = state.palette.window == DARK.window;
    let at_once = state.purpose == Purpose::Update && state.work.is_some();
    let reporter = state.reporter.clone();
    let pointer: *mut State = &mut state;
    let hwnd = create_window(caption, pointer, scale, dark)?;
    reporter.0.window.store(hwnd as usize, Ordering::SeqCst);
    if at_once {
        // SAFETY: this thread's own window; `start` spawns a thread and sends
        // nothing.
        unsafe { with_state(hwnd, start) };
    }
    // The first sentence may already be the longest one this window will ever
    // show: `report` opens straight onto an answer.
    fit_to(hwnd);
    show_window(hwnd);

    let finished_cleanly = pump(hwnd);
    reporter.0.window.store(0, Ordering::SeqCst);

    // The window proc holds the state for as long as the window lives, and
    // `pump` does not return until it has been destroyed, so reading the
    // step back here cannot race with anything.
    Some(match (&state.step, finished_cleanly) {
        (Step::Ready, true) => Step::Failed(NOT_STARTED.to_string()),
        (step, true) => step.clone(),
        (_, false) => Step::Failed(LOOP_FAILED.to_string()),
    })
}

/// The class name, which is also what a second instance would find already
/// registered. Registering the same class twice in one process fails, and
/// this window is only ever built once, so the failure is simply reported.
const CLASS: &str = "BrokeySetupWindow";

fn register_class() -> Option<u16> {
    let name = wide_null(CLASS);
    // SAFETY: `GetModuleHandleW(null)` is the documented way to ask for this
    // process's own module and cannot fail for it.
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    // Brokey's own icon, which `tauri-build` puts into the executable under
    // the number of the stock one; the stock one where it is not.
    // SAFETY: the loads take an identifier rather than a pointer to a name; a
    // failure comes back as a null handle, which `RegisterClassW` accepts as
    // "no icon" and "no cursor".
    let (icon, cursor) = unsafe {
        let own = LoadIconW(instance, IDI_APPLICATION);
        (
            if own.is_null() {
                LoadIconW(std::ptr::null_mut(), IDI_APPLICATION)
            } else {
                own
            },
            LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
        )
    };
    let class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(window_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: icon,
        hCursor: cursor,
        // Null, because `WM_ERASEBKGND` is answered rather than left to a
        // brush: the whole client area is painted from one off-screen bitmap
        // and a background wiped first would show as a flicker.
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: name.as_ptr(),
    };
    // SAFETY: `class` is fully initialised and `name` is alive above this
    // call, so `lpszClassName` is not dangling. A failure is a zero atom.
    let atom = unsafe { RegisterClassW(&class) };
    (atom != 0).then_some(atom)
}

/// Builds the window, hidden and centred on the primary screen, with the
/// state pointer already in place so the first paint finds it.
///
/// **`state` is a raw pointer rather than a `&mut State` on purpose.**
/// Publishing the pointer makes the window proc able to reach the state, and
/// several of the calls below send messages straight into that proc, so a
/// `&mut State` held across them would be aliased by the one the proc takes.
/// The scale is passed by value for the same reason: nothing here reads
/// through the pointer at all.
fn create_window(caption: &str, state: *mut State, scale: f32, dark: bool) -> Option<HWND> {
    let px = |n: i32| scaled(n, scale);
    let name = wide_null(CLASS);
    let caption = wide_null(caption);

    // The client area is the size that matters; this asks Windows how much
    // border and title bar to add so the drawing area is exactly the size the
    // layout was written for.
    let mut frame = RECT {
        left: 0,
        top: 0,
        right: px(size::WIDTH),
        bottom: px(size::HEIGHT),
    };
    // SAFETY: `frame` is a fully initialised `RECT` this call reads and
    // writes; `STYLE` holds no `WS_OVERLAPPEDWINDOW` bits this call rejects.
    unsafe { AdjustWindowRect(&mut frame, STYLE, 0) };
    let width = frame.right - frame.left;
    let height = frame.bottom - frame.top;

    // SAFETY: both metrics are plain reads of the primary screen's size.
    let (screen_w, screen_h) =
        unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };

    // SAFETY: `GetModuleHandleW(null)` cannot fail for this process.
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    // SAFETY: the class was registered in this process and both strings are
    // alive above the call. The window is created hidden, so nothing is drawn
    // before the state pointer is published below.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            name.as_ptr(),
            caption.as_ptr(),
            STYLE,
            (screen_w - width) / 2,
            (screen_h - height) / 2,
            width,
            height,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return None;
    }

    // SAFETY: `hwnd` is this thread's own live window, and the pointer is to
    // a `State` the caller keeps alive for longer than the window: `open`
    // owns the box and does not return until `pump` has seen `WM_DESTROY`.
    // No reference to that state exists in this function, so publishing it
    // here aliases nothing.
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize) };

    // A light title bar over a dark window looks like two windows. This is
    // Windows 10 1809 and later; on anything older the call fails and the
    // title bar stays light, which is a blemish and not a failure.
    let dark = i32::from(dark);
    // SAFETY: the attribute takes a `BOOL`, and `dark` is a live `i32` of
    // exactly the size passed. An unsupported attribute answers a failed
    // `HRESULT`, which is ignored here on purpose.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        )
    };

    Some(hwnd)
}

/// The window's style, in one place because `AdjustWindowRect` and
/// `CreateWindowExW` have to be told the same one or the client area comes
/// out the wrong size.
const STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;

/// Puts the window on the screen.
///
/// Separate from `create_window` because `ShowWindow` sends `WM_SHOWWINDOW`,
/// `WM_ERASEBKGND` and `WM_ACTIVATE` straight into the window proc, which
/// takes the state: no reference to it may be alive here, and none is.
fn show_window(hwnd: HWND) {
    // SAFETY: `hwnd` is this thread's own live window, and this only asks it
    // to appear.
    unsafe { ShowWindow(hwnd, SW_SHOWNORMAL) };
}

/// Grows the window, if it has to, so the whole sentence fits.
///
/// The sentences are not all one length. The longest carries a path out of the
/// user's own profile and an error string from Windows, so the tallest is not
/// known when the window is made, and a box sized for the design's worst case
/// silently loses the last line of anything longer. That line is the one
/// saying what to do about it, which makes it the worst line to lose.
///
/// So the sentence that is up is measured with `DT_CALCRECT` and the window is
/// given exactly the height it needs, about its own centre. It only ever
/// grows past [`size::HEIGHT`], never below it.
///
/// Called from outside [`with_state`], never inside one: `SetWindowPos` sends
/// messages into the window proc.
fn fit_to(hwnd: HWND) {
    // SAFETY: the state pointer is published or it is not; `with_state` says
    // which, and the closure only copies what it needs before returning.
    let Some((line, note, scale)) =
        (unsafe { with_state(hwnd, |s| (s.step.line(), s.step.note(), s.scale)) })
    else {
        return;
    };
    let px = |n: i32| scaled(n, scale);

    // SAFETY: the window's own device context, released again below.
    let dc = unsafe { GetDC(hwnd) };
    if dc.is_null() {
        return;
    }
    let body = font(px(size::BODY_TEXT), 400);
    let room = px(size::WIDTH) - px(size::MARGIN) * 2;
    let texts = texts_height(dc, body, &line, note, room, px(size::SMALL_GAP));
    // SAFETY: the font was made above and is selected nowhere any more.
    unsafe {
        DeleteObject(body);
        ReleaseDC(hwnd, dc);
    }

    // `content_height` is the same statement `draw` lays out from, so the
    // two cannot drift. The minimum is the window's own and stays here:
    // the sentence simply gets more room than it asked for.
    let wanted = content_height(scale, texts).max(px(size::HEIGHT));

    let mut frame = RECT {
        left: 0,
        top: 0,
        right: px(size::WIDTH),
        bottom: wanted,
    };
    let mut current = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: both rectangles are live for their calls, and `STYLE` is the
    // style this window was created with.
    unsafe {
        AdjustWindowRect(&mut frame, STYLE, 0);
        GetWindowRect(hwnd, &mut current);
    }
    let width = frame.right - frame.left;
    let height = frame.bottom - frame.top;
    if width == current.right - current.left && height == current.bottom - current.top {
        return;
    }
    // About its own centre, so a window that grows stays where it was rather
    // than walking down the screen.
    let left = (current.left + current.right) / 2 - width / 2;
    let top = (current.top + current.bottom) / 2 - height / 2;
    // SAFETY: `hwnd` is this thread's own live window. This sends
    // `WM_WINDOWPOSCHANGED` and `WM_SIZE` into the window proc, which is why
    // no reference to the state is alive at this point.
    unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            left,
            top,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
}

/// How tall the sentence is, with the quieter one under it, in a given width.
fn texts_height(
    hdc: HDC,
    with: HFONT,
    line: &str,
    note: Option<&str>,
    width: i32,
    gap: i32,
) -> i32 {
    wrapped_height(hdc, with, line, width)
        + note.map_or(0, |n| gap + wrapped_height(hdc, with, n, width))
}

/// How tall one sentence is, wrapped to a width.
fn wrapped_height(hdc: HDC, with: HFONT, what: &str, width: i32) -> i32 {
    let mut needed = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: 0,
    };
    // `DT_CALCRECT` writes the height and draws nothing.
    let format = DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX | DT_CALCRECT;
    text(hdc, what, &mut needed, with, 0, format);
    needed.bottom - needed.top
}

/// The message loop, until the window is destroyed.
///
/// `true` when it ended because the window was closed, which is every run
/// anybody will ever see. `false` when `GetMessageW` itself failed, where
/// carrying on would spin and the caller has to say something other than
/// "nothing was installed". That path leaves the window standing, because
/// `DestroyWindow` sends and there is no loop left to carry the messages, so
/// the pointer in its user data word is cleared on the way out: the `Box` it
/// points at is dropped as soon as `open` returns, and a window holding a
/// freed pointer is a thing to leave behind even when nothing will dispatch
/// to it again.
fn pump(hwnd: HWND) -> bool {
    // SAFETY: `MSG` is a plain C structure of integers, a window handle and a
    // point, for which all zeroes is a valid value; `GetMessageW` overwrites
    // every field of it before anything below reads one.
    let mut message: MSG = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: `message` is a live `MSG` this call fills; a null window
        // handle is the documented way to ask for every message on this
        // thread, which is the only thread with a window on it.
        let got = unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) };
        if got == 0 {
            // `WM_QUIT`, which `WM_DESTROY` posted.
            return true;
        }
        if got < 0 {
            // SAFETY: a plain write of zero into this window's own user data
            // word, which is what `with_state` reads and answers `None` to.
            // Nothing is dispatched after this, and a `with_state` from a
            // stray send would now find nothing rather than a freed box.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            return false;
        }
        // SAFETY: `message` was filled by the call above and is untouched
        // since, which is what both of these require.
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// Borrows the window's state for exactly as long as `f` runs.
///
/// **Nothing inside `f` may call anything that *sends* a message to this
/// window**, because that re-enters [`window_proc`], which would take a
/// second `&mut State` out of the same pointer while this one is still alive.
/// That is aliasing, whatever today's code generator makes of it. The calls
/// that are safe inside `f` are the ones that queue rather than send:
/// `InvalidateRect` and `PostMessageW`. `DestroyWindow`, `ShowWindow` and
/// `SetWindowPos` all send, and every one of them in this file is called from
/// outside a `with_state`.
///
/// **There is one sanctioned exception and it is [`paint`].** `paint` runs
/// inside a `with_state`, and its `BeginPaint` sends `WM_ERASEBKGND` straight
/// back into [`window_proc`], because [`redraw`] invalidates with the erase
/// flag set. It is safe for one reason only: the `WM_ERASEBKGND` arm is a
/// bare `=> 1` that never calls `with_state`, so the re-entry takes no second
/// reference and returns before `BeginPaint` does. The rule above is what
/// holds; this is the one place where a send is answered by a branch that
/// touches no state, and it stays that way. Answering `WM_ERASEBKGND` with
/// anything that reads or writes `State` would be the bug the rule exists to
/// prevent.
///
/// `None` before `create_window` has published the pointer, which is when
/// `CreateWindowExW` is still sending the window its first few messages.
///
/// # Safety
///
/// `hwnd` must be this thread's own window, whose user data word holds either
/// zero or a pointer published by [`create_window`] to a `State` that outlives
/// the window.
unsafe fn with_state<R>(hwnd: HWND, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    // SAFETY: a plain read of this window's own user data word, which is 0
    // until `create_window` writes the pointer into it.
    let pointer = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut State;
    if pointer.is_null() {
        return None;
    }
    // SAFETY: the pointer was published by `create_window` out of a box `open`
    // keeps alive until `pump` returns, and `pump` does not return until this
    // window has been destroyed. Messages are dispatched one at a time on the
    // one thread that owns the window, and this reference dies with `f`, which
    // is documented above as calling nothing that could re-enter the proc. So
    // no second reference to the same state can exist while this one does.
    Some(f(unsafe { &mut *pointer }))
}

/// The window proc. Every branch reaches the state through [`with_state`] and
/// lets go of it before doing anything that would come back here.
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        // Answered so the background is never wiped before the paint below
        // draws over it, which is what a flicker is.
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            // SAFETY: this window's own state, and `paint` only draws.
            unsafe { with_state(hwnd, |state| paint(hwnd, state)) };
            0
        }
        WM_MOUSEMOVE => {
            // SAFETY: this window's own state; `redraw` queues an invalid
            // region and sends nothing, and neither does asking to be told
            // when the pointer leaves.
            unsafe {
                with_state(hwnd, |state| {
                    let now = button_at(state, lparam);
                    if state.hovered != now {
                        state.hovered = now;
                        watch_for_leaving(hwnd);
                        redraw(hwnd);
                    }
                })
            };
            0
        }
        WM_MOUSELEAVE => {
            // SAFETY: as above.
            unsafe {
                with_state(hwnd, |state| {
                    if state.hovered.take().is_some() {
                        redraw(hwnd);
                    }
                })
            };
            0
        }
        WM_LBUTTONDOWN => {
            // SAFETY: as above.
            unsafe {
                with_state(hwnd, |state| {
                    state.pressed = button_at(state, lparam);
                    if state.pressed.is_some() {
                        redraw(hwnd);
                    }
                })
            };
            0
        }
        WM_LBUTTONUP => {
            // SAFETY: this window's own state; `act` starts a thread or a
            // process and sends nothing, and the destroying is done outside.
            let destroy = unsafe {
                with_state(hwnd, |state| {
                    let pressed = state.pressed.take();
                    match pressed {
                        Some(_) if pressed == button_at(state, lparam) => act(state, pressed),
                        _ => false,
                    }
                })
            }
            .unwrap_or(false);
            settle(hwnd, destroy);
            0
        }
        WM_KEYDOWN => {
            let key = wparam as u16;
            // SAFETY: this window's own state, and the same rule as above.
            let destroy = unsafe {
                with_state(hwnd, |state| match key {
                    VK_RETURN | VK_SPACE => {
                        let focused = state.focused;
                        act(state, focused)
                    }
                    VK_ESCAPE => close(state),
                    VK_TAB => {
                        // The high bit says the key is down.
                        move_focus(state, GetKeyState(VK_SHIFT as i32) < 0);
                        false
                    }
                    _ => false,
                })
            }
            .unwrap_or(false);
            settle(hwnd, destroy);
            0
        }
        WM_CLOSE => {
            // SAFETY: this window's own state, read and let go of at once.
            // A window with no state yet has nothing to protect, so it closes.
            let destroy = unsafe { with_state(hwnd, close) }.unwrap_or(true);
            settle(hwnd, destroy);
            0
        }
        STEP_READY => {
            // SAFETY: this window's own state; taking the step out of the
            // mutex and rewording the window sends nothing.
            let (destroy, asks) = unsafe { with_state(hwnd, next_step) }.unwrap_or_default();
            if asks {
                // Windows' question comes up in front of the window it is
                // asked for, so that window is brought to the front first.
                // SAFETY: this thread's own live window, and no reference to
                // the state is alive.
                unsafe { SetForegroundWindow(hwnd) };
            }
            settle(hwnd, destroy);
            0
        }
        WM_DESTROY => {
            // SAFETY: ends `pump`'s loop. Nothing here touches the state:
            // `open` owns the box and takes its answer back once `pump`
            // returns.
            unsafe { PostQuitMessage(0) };
            0
        }
        // SAFETY: the default handling of everything else, arguments passed
        // through unchanged.
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

/// What happens after the state has been let go of: the window is resized to
/// whatever it now has to say, redrawn, and destroyed if it was asked to be.
///
/// All three of these send messages back into [`window_proc`], which is the
/// whole reason they are here and not inside the [`with_state`] above.
fn settle(hwnd: HWND, destroy: bool) {
    if destroy {
        // SAFETY: `hwnd` is this thread's own live window, and destroying it
        // is what sends the `WM_DESTROY` that ends `pump`.
        unsafe { DestroyWindow(hwnd) };
        return;
    }
    fit_to(hwnd);
    redraw(hwnd);
}

/// Takes the next step out of the inbox and puts it up. Answers whether the
/// window should go, and whether Windows is about to ask its question.
fn next_step(state: &mut State) -> (bool, bool) {
    let next = state
        .reporter
        .0
        .inbox
        .lock()
        .unwrap_or_else(|held| held.into_inner())
        .pop_front();
    let Some(step) = next else {
        return (false, false);
    };
    state.show(step);
    let over = !state.step.holds_work();
    (
        state.step == Step::Finished || (over && state.closing),
        state.step == Step::AskingPermission,
    )
}

/// A button, pressed. Answers whether the window should be destroyed, which
/// the caller does once it has let go of the state.
fn act(state: &mut State, which: Option<usize>) -> bool {
    let Some(button) = which.and_then(|i| state.buttons().get(i).copied()) else {
        return false;
    };
    match button.act {
        Act::Install | Act::Again => {
            start(state);
            false
        }
        Act::Cancel => {
            state.reporter.give_up();
            false
        }
        Act::Releases => {
            super::open_releases_page();
            false
        }
        Act::Close => true,
    }
}

/// The window was asked to close: the X, Alt+F4 or Escape. Answers whether it
/// may at once.
///
/// It may not while Windows Installer is running. Refused rather than made to
/// cancel: msiexec is elevated and this process is not, so there is nothing
/// this window could do to stop it, and closing would only hide an install
/// that carried on anyway. While it is only waiting, closing gives the wait up,
/// and the window goes once the work has answered.
fn close(state: &mut State) -> bool {
    if !state.step.holds_work() {
        return true;
    }
    if state.step.can_cancel() && state.reporter.give_up() {
        state.closing = true;
    }
    false
}

/// Tab and Shift+Tab, round the buttons there are.
fn move_focus(state: &mut State, back: bool) {
    let count = state.buttons().len();
    if count == 0 {
        return;
    }
    state.ring = true;
    state.focused = Some(match (state.focused, back) {
        (None, false) => 0,
        (None, true) => count - 1,
        (Some(at), false) => (at + 1) % count,
        (Some(at), true) => (at + count - 1) % count,
    });
}

/// Starts the work on a thread of its own, so the window keeps painting and
/// keeps answering Windows while msiexec runs. An install that ran on this
/// thread would leave the window unredrawn and marked as not responding for
/// the whole of it.
fn start(state: &mut State) {
    let Some(work) = state.work.clone() else {
        return;
    };
    // A step that holds the window is up before the thread exists. An update
    // begins while the Brokey that started it is closing; a first install has
    // nothing to wait for as a rule, and says so if it has.
    state.show(match state.purpose {
        Purpose::Update => Step::WaitingForBrokey,
        Purpose::Install => Step::Installing,
    });
    let reporter = state.reporter.clone();
    reporter.0.permit.store(WAITING, Ordering::SeqCst);
    std::thread::spawn(move || {
        // A panic in the work would otherwise leave this window waiting for a
        // message that never came, with no button and no way to close it.
        // Caught here so it becomes a sentence instead.
        let last = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&reporter)))
            .unwrap_or_else(|_| Step::Failed(BROKE.to_string()));
        reporter.say(last);
    });
}

/// Which button a point in `lparam` is on.
fn button_at(state: &State, lparam: LPARAM) -> Option<usize> {
    // The low and high halves of `lParam` are the x and y of the pointer, in
    // client coordinates, and both are signed: a drag can leave the window.
    let x = (lparam & 0xFFFF) as i16 as i32;
    let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
    state
        .rects
        .iter()
        .position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
}

/// Asks for a `WM_MOUSELEAVE` when the pointer goes, without which a button
/// the pointer left sideways stays lit.
fn watch_for_leaving(hwnd: HWND) {
    let mut track = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    // SAFETY: a fully initialised structure of the size it says it is.
    unsafe { TrackMouseEvent(&mut track) };
}

fn redraw(hwnd: HWND) {
    // SAFETY: `hwnd` is live; a null rectangle asks for the whole client
    // area, and `1` asks for the background to be counted as invalid too,
    // which `WM_ERASEBKGND` then declines to wipe.
    unsafe { InvalidateRect(hwnd, std::ptr::null(), 1) };
}

/// Everything the window shows, drawn into an off-screen bitmap and copied
/// over in one go. Drawing straight onto the screen would show the header,
/// then the text, then the button, which reads as a flicker every time the
/// stage changes.
fn paint(hwnd: HWND, state: &mut State) {
    let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
    // SAFETY: `ps` is a live `PAINTSTRUCT` this call fills, and every path
    // below reaches the matching `EndPaint`.
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };

    let mut client = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `hwnd` is live and `client` is a live `RECT` this call fills.
    unsafe { GetClientRect(hwnd, &mut client) };
    let (width, height) = (client.right, client.bottom);

    // SAFETY: `hdc` came from `BeginPaint` above and is valid until
    // `EndPaint`; the bitmap is made to match it and is selected into the
    // memory context before anything is drawn.
    let (memory, bitmap, previous) = unsafe {
        let memory = CreateCompatibleDC(hdc);
        let bitmap = CreateCompatibleBitmap(hdc, width, height);
        let previous = SelectObject(memory, bitmap);
        (memory, bitmap, previous)
    };

    draw(state, memory, width, height);

    // SAFETY: both contexts are live, the rectangle is the bitmap's own size,
    // and every object created above is put back and deleted here.
    unsafe {
        BitBlt(hdc, 0, 0, width, height, memory, 0, 0, SRCCOPY);
        SelectObject(memory, previous);
        DeleteObject(bitmap);
        DeleteDC(memory);
        EndPaint(hwnd, &ps);
    }
}

/// The drawing itself, on whatever context it is given.
fn draw(state: &mut State, hdc: HDC, width: i32, height: i32) {
    let ink = state.palette;
    let margin = state.px(size::MARGIN);
    let header = state.px(size::HEADER);
    let hairline = state.px(1).max(1);

    fill(hdc, 0, 0, width, header, ink.chrome);
    fill(hdc, 0, header, width, header + hairline, ink.line);
    fill(hdc, 0, header + hairline, width, height, ink.window);

    // SAFETY: a mode set on a live context, so text is drawn without a box of
    // background colour behind every glyph.
    unsafe { SetBkMode(hdc, TRANSPARENT as i32) };

    let title_font = font(state.px(size::TITLE_TEXT), 600);
    let body_font = font(state.px(size::BODY_TEXT), 400);
    let button_font = font(state.px(size::BUTTON_TEXT), 600);

    let mut title_box = RECT {
        left: margin,
        top: 0,
        right: width - margin,
        bottom: header,
    };
    text(
        hdc,
        &state.heading,
        &mut title_box,
        title_font,
        ink.text_strong,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
    );

    // The inverse of `content_height`, taken from `content_height` itself
    // rather than written out again: asked what a sentence of no height at
    // all would need, the answer is everything below the sentence, so what
    // is left of the client area is exactly the sentence's room. Everything
    // under it then follows downward, and `fit_to` sizing the window and this
    // placing things in it are one statement.
    let gap = state.px(size::GAP);
    let track = state.px(size::TRACK).max(1);
    let line_top = state.px(size::LINE_TOP);
    let line_bottom = line_top + (height - content_height(state.scale, 0));
    let track_top = line_bottom + gap;
    let button_top = track_top + track + gap;

    let body_format = DT_LEFT | DT_TOP | DT_WORDBREAK | DT_NOPREFIX;
    let line = state.step.line();
    let mut line_box = RECT {
        left: margin,
        top: line_top,
        right: width - margin,
        bottom: line_bottom,
    };
    text(hdc, &line, &mut line_box, body_font, ink.text, body_format);
    if let Some(note) = state.step.note() {
        let above = wrapped_height(hdc, body_font, &line, width - margin * 2);
        let mut note_box = RECT {
            left: margin,
            top: line_top + above + state.px(size::SMALL_GAP),
            right: width - margin,
            bottom: line_bottom,
        };
        text(hdc, note, &mut note_box, body_font, ink.muted, body_format);
    }

    // The track, and as much of it filled as is known to be done. `None` is an
    // empty one: nothing has measured how far it has got, so there is nothing
    // honest to fill it with.
    if state.step.has_bar() {
        let right = width - margin;
        let bottom = track_top + track;
        fill(hdc, margin, track_top, right, bottom, ink.line);
        if let Some(done) = state.step.progress(state.purpose) {
            let filled = margin + ((right - margin) as f32 * done.clamp(0.0, 1.0)).round() as i32;
            fill(hdc, margin, track_top, filled, bottom, ACCENT);
        }
    }

    // The buttons, placed from the right: the last one carries the window.
    let buttons = state.buttons();
    let mut rects = Vec::with_capacity(buttons.len());
    let mut right = width - margin;
    for button in buttons.iter().rev() {
        let button_width = (measure(hdc, button_font, button.label)
            + state.px(size::BUTTON_PADDING) * 2)
            .max(state.px(size::BUTTON_MIN));
        rects.push(RECT {
            left: right - button_width,
            top: button_top,
            right,
            bottom: height - margin,
        });
        right -= button_width + state.px(size::SMALL_GAP);
    }
    rects.reverse();
    for (i, (button, rect)) in buttons.iter().zip(&rects).enumerate() {
        let held = state.pressed == Some(i);
        let (fill_colour, label_colour) = match (button.primary, held) {
            (true, true) => (ink.accent_dim, ACCENT_INK),
            (true, false) => (ACCENT, ACCENT_INK),
            (false, true) => (ink.line, ink.text),
            (false, false) if state.hovered == Some(i) => (ink.control_hover, ink.text),
            (false, false) => (ink.control, ink.text),
        };
        let radius = state.px(size::BUTTON_RADIUS);
        rounded(hdc, rect, radius, fill_colour);
        if state.ring && state.focused == Some(i) {
            ring(hdc, rect, radius, hairline * 2, ink.text_strong);
        } else if !button.primary {
            ring(hdc, rect, radius, hairline, ink.line);
        }
        let mut label_box = *rect;
        text(
            hdc,
            button.label,
            &mut label_box,
            button_font,
            label_colour,
            DT_SINGLELINE | DT_VCENTER | windows_sys::Win32::Graphics::Gdi::DT_CENTER | DT_NOPREFIX,
        );
    }
    state.rects = rects;

    // SAFETY: the three fonts were created in this call and nothing holds
    // them once the drawing above has finished. A GDI object leaked here
    // would be leaked on every repaint.
    unsafe {
        DeleteObject(title_font);
        DeleteObject(body_font);
        DeleteObject(button_font);
    }
}

/// A rectangle of one colour.
fn fill(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32, colour: COLORREF) {
    let rect = RECT {
        left,
        top,
        right,
        bottom,
    };
    // SAFETY: the brush is created, used and deleted here, and `rect` is live
    // for the call that reads it.
    unsafe {
        let brush = CreateSolidBrush(colour);
        FillRect(hdc, &rect, brush);
        DeleteObject(brush);
    }
}

/// A rounded rectangle of one colour, with no outline: the border a pen would
/// draw is not in the button's specification.
fn rounded(hdc: HDC, rect: &RECT, radius: i32, colour: COLORREF) {
    // SAFETY: the brush is created, selected, put back and deleted here; the
    // stock null pen is owned by the system and is not deleted. `RoundRect`
    // takes the corner's full width and height, which is twice the radius.
    unsafe {
        let brush = CreateSolidBrush(colour);
        let old_brush = SelectObject(hdc, brush);
        let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
        RoundRect(
            hdc,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            radius * 2,
            radius * 2,
        );
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_brush);
        DeleteObject(brush);
    }
}

/// A line of a given thickness just inside a rounded rectangle's edge.
fn ring(hdc: HDC, rect: &RECT, radius: i32, thickness: i32, colour: COLORREF) {
    // SAFETY: the region and the brush are both made, used and deleted here.
    unsafe {
        let region = CreateRoundRectRgn(
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            radius * 2,
            radius * 2,
        );
        let brush = CreateSolidBrush(colour);
        FrameRgn(hdc, region, brush, thickness, thickness);
        DeleteObject(brush);
        DeleteObject(region);
    }
}

/// Text in a box, in one colour and one font.
fn text(hdc: HDC, what: &str, box_: &mut RECT, with: HFONT, colour: COLORREF, format: u32) {
    let mut wide_text = wide_null(what);
    let count = wide_text.len() as i32 - 1;
    // SAFETY: `wide_text` and `box_` are both alive for the whole call, the
    // count excludes the terminator `wide_null` appended, and the font is put back
    // before this returns so the context is left as it was found.
    unsafe {
        let old = SelectObject(hdc, with);
        SetTextColor(hdc, colour);
        DrawTextW(hdc, wide_text.as_mut_ptr(), count, box_, format);
        SelectObject(hdc, old);
    }
}

/// How wide a label is in a given font, which is what sizes the button.
fn measure(hdc: HDC, with: HFONT, what: &str) -> i32 {
    let wide_text = wide_null(what);
    let mut size = SIZE { cx: 0, cy: 0 };
    // SAFETY: the string and `size` are both alive for the call, the count
    // excludes the terminator, and the font is put back afterwards.
    unsafe {
        let old = SelectObject(hdc, with);
        GetTextExtentPoint32W(
            hdc,
            wide_text.as_ptr(),
            wide_text.len() as i32 - 1,
            &mut size,
        );
        SelectObject(hdc, old);
    }
    size.cx
}

/// A font of a given pixel height and weight.
///
/// Segoe UI rather than Archivo, which is the family `tokens.css` asks for.
/// Archivo is bundled inside Brokey and read by the WebView from there; it is
/// not installed on the machine, and this window runs **before** Brokey is
/// installed, so there is no Archivo for GDI to find. `tokens.css:37` lists
/// Segoe UI in `--font-ui`'s own fallback stack, which makes this the
/// family the page would fall back to on the same machine.
fn font(height: i32, weight: i32) -> HFONT {
    let face = wide_null("Segoe UI");
    // SAFETY: `face` is alive for the call, and every other argument is a
    // documented constant. A negative height asks for that character height
    // rather than that cell height, which is what a CSS pixel size means.
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_TT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            face.as_ptr(),
        )
    }
}

/// Screen dots per `tokens.css` pixel, which is 1 on a 96 dpi screen and 1.5
/// on a 144 dpi one.
fn screen_scale() -> f32 {
    declare_dpi_awareness();
    // SAFETY: a null window handle asks for the screen's own device context,
    // which every process may read; it is released again below.
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        if screen.is_null() {
            return 1.0;
        }
        let dpi = GetDeviceCaps(screen, LOGPIXELSX as i32);
        ReleaseDC(std::ptr::null_mut(), screen);
        if dpi <= 0 { 1.0 } else { dpi as f32 / 96.0 }
    }
}

/// Tells Windows this process draws at the screen's own resolution, once.
///
/// **Order is the whole of this function.** Windows answers 96 dpi to any
/// process that has not said otherwise, and `brokey.exe`'s manifest says
/// nothing about it, so asking for the dpi before declaring awareness gets 96
/// whatever the screen really is: the scale comes out 1.0, the window is drawn
/// two thirds of the size it should be on a 150% display, and Windows then
/// stretches it into a blur. That is what this file did until it was reviewed,
/// and it went unseen because the machine it was written on runs at 96 dpi.
///
/// Declaring it here rather than at a caller is what makes reading the dpi
/// first impossible: [`screen_scale`] is the only thing in this file that
/// reads it, and this is its first line.
///
/// Per-monitor awareness would mean answering `WM_DPICHANGED`, and this
/// window opens in the middle of the primary screen and closes there. System
/// awareness is what that needs.
fn declare_dpi_awareness() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: a constant in, a `BOOL` out, and it is documented as having
        // to be called before any window exists, which is where this is. It
        // fails on Windows 8.1 and older, where the window is drawn unaware
        // and stretched: a blurred window, not a broken one.
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE) };
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **The check that [`fit_to`] and [`draw`] are one statement.** They lay
    /// the same run of things out in opposite directions, and before
    /// [`content_height`] existed the only thing keeping them in step was a
    /// comment saying they had to be, so the only way to notice they had
    /// drifted was to look at the window on a high-DPI screen. That is the
    /// exact blind spot that let the DPI defect through: this machine runs at
    /// 96 dpi, where every scale here is 1.0 and nothing shows.
    ///
    /// So this asserts the inverse holds at the scales Windows actually
    /// offers: a window given exactly the height a sentence asks for leaves
    /// that sentence exactly the room it asked for. No window, no device
    /// context and no message loop.
    #[test]
    fn what_draw_gives_the_sentence_is_what_fit_to_asked_for() {
        for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
            for text in [0, 1, 17, 40, 200] {
                let height = content_height(scale, text);

                // What `draw` does with that height: the sentence is given
                // whatever a sentence of no height at all would have left
                // over, which has to be the height it asked for.
                let line_top = scaled(size::LINE_TOP, scale);
                let line_bottom = line_top + (height - content_height(scale, 0));
                let room = line_bottom - line_top;
                assert_eq!(
                    room, text,
                    "at scale {scale} a sentence of {text} px was left {room} px of room"
                );

                // And the rest of the stack, placed downward from there as
                // `draw` places it, has to land exactly on the bottom margin:
                // not short of it, and not off the edge of the window.
                let track_top = line_bottom + scaled(size::GAP, scale);
                let button_top =
                    track_top + scaled(size::TRACK, scale).max(1) + scaled(size::GAP, scale);
                let bottom =
                    button_top + scaled(size::BUTTON_HEIGHT, scale) + scaled(size::MARGIN, scale);
                assert_eq!(
                    bottom, height,
                    "at scale {scale} the stack ended at {bottom} in a window {height} tall"
                );
            }
        }
    }

    /// Every part of the stack is in the height. Written out once here, so
    /// dropping one from [`content_height`] is a failing test rather than a
    /// button drawn off the bottom edge of the window.
    #[test]
    fn the_height_is_the_whole_stack() {
        let text = 30;
        assert_eq!(
            content_height(1.0, text),
            size::LINE_TOP
                + text
                + size::GAP
                + size::TRACK
                + size::GAP
                + size::BUTTON_HEIGHT
                + size::MARGIN
        );
    }

    /// [`draw`] never draws a track thinner than a pixel, because a rail that
    /// is not there reads differently from an empty one. The height has to
    /// reserve that same pixel or the two drift apart at the small end, which
    /// is the half of the scale range nobody looks at.
    #[test]
    fn the_track_keeps_its_pixel_at_every_scale() {
        for scale in [0.1_f32, 0.25, 0.5, 1.0] {
            let everything_else = scaled(size::LINE_TOP, scale)
                + scaled(size::GAP, scale) * 2
                + scaled(size::BUTTON_HEIGHT, scale)
                + scaled(size::MARGIN, scale);
            assert!(
                content_height(scale, 0) - everything_else >= 1,
                "at scale {scale} the track was rounded away"
            );
        }
    }

    /// The colours are `tokens.css`'s, converted once and written down. The
    /// ones that carry the brand are pinned here so a change made in one place
    /// and not the other is a failing test rather than an installer that is
    /// quietly a different red from the application it installs.
    ///
    /// `tools/make-art.py` prints `accent #D42B48` on every run, which is
    /// where this value comes from.
    #[test]
    fn the_palette_is_the_one_the_page_uses() {
        assert_eq!(ACCENT, rgb(0xD4, 0x2B, 0x48), "--accent-fixed");
        assert_eq!(DARK.window, rgb(0x11, 0x12, 0x14), "--window");
        // A COLORREF is `0x00BBGGRR`, so the blue of the accent ends up in
        // the top byte of the three. Written out because getting this the
        // wrong way round paints a window nobody would recognise.
        assert_eq!(ACCENT, 0x00482BD4);
        // Text on an accent fill is white here, not the window's own ground:
        // `--accent-ink-fixed` overrides the house near-black because that
        // near-black reads 3.78:1 on this red and white reads 4.95:1.
        assert_eq!(ACCENT_INK, rgb(0xFF, 0xFF, 0xFF));
    }

    fn state(purpose: Purpose, step: Step) -> State {
        blank(purpose, "0.2.0", step)
    }

    /// Cancel and the install both ask for the same change, so there is no
    /// moment at which both get it.
    #[test]
    fn cancel_and_the_install_cannot_both_win() {
        let first = Reporter::to_nobody();
        assert!(first.give_up());
        assert!(first.given_up());
        assert!(!first.go_ahead(), "nothing is installed after Cancel");

        let second = Reporter::to_nobody();
        assert!(second.go_ahead());
        assert!(!second.give_up(), "Cancel is too late");
        assert!(!second.given_up());
    }

    #[test]
    fn the_window_closes_only_when_nothing_is_going_on() {
        for step in [Step::AskingPermission, Step::Installing, Step::Starting] {
            let mut busy = state(Purpose::Update, step);
            assert!(!close(&mut busy));
            assert!(!busy.closing);
            assert!(!busy.reporter.given_up());
        }
        let mut waiting = state(Purpose::Update, Step::WaitingForBrokey);
        assert!(!close(&mut waiting), "not before the work has let go");
        assert!(waiting.closing && waiting.reporter.given_up());
        assert!(close(&mut state(Purpose::Install, Step::Ready)));
    }

    /// Enter on a window that has just come up in front of something else
    /// must not cancel the update.
    #[test]
    fn enter_presses_the_main_button_and_never_cancel() {
        let mut waiting = state(Purpose::Update, Step::WaitingForBrokey);
        assert_eq!(waiting.focused, None);
        let focused = waiting.focused;
        assert!(!act(&mut waiting, focused));
        assert!(!waiting.reporter.given_up());

        let mut failed = state(Purpose::Update, Step::Ready);
        failed.work = Some(Arc::new(|_| Step::Finished));
        failed.show(Step::Failed("It stopped.".into()));
        assert_eq!(failed.focused, Some(2), "Close");
        move_focus(&mut failed, false);
        assert_eq!(failed.focused, Some(0));
        move_focus(&mut failed, true);
        assert_eq!(failed.focused, Some(2));
    }

    /// A copy that carries no package has nothing to try again.
    #[test]
    fn a_window_that_only_reports_offers_no_second_try() {
        let report = state(Purpose::Install, Step::Failed("No package.".into()));
        let acts: Vec<Act> = report.buttons().iter().map(|b| b.act).collect();
        assert_eq!(acts, vec![Act::Releases, Act::Close]);
    }

    #[test]
    fn a_step_arrives_in_order_and_the_last_one_closes_a_window_that_is_done() {
        let mut state = state(Purpose::Update, Step::WaitingForBrokey);
        let inbox = state.reporter.clone();
        inbox.0.inbox.lock().unwrap().extend([
            Step::AskingPermission,
            Step::Installing,
            Step::Finished,
        ]);
        assert_eq!(next_step(&mut state), (false, true));
        assert_eq!(next_step(&mut state), (false, false));
        assert_eq!(state.step, Step::Installing);
        assert_eq!(next_step(&mut state), (true, false));
        assert_eq!(next_step(&mut state), (false, false), "nothing is left");
    }

    #[test]
    fn what_the_window_answers_without_an_install_is_a_sentence() {
        for said in [NOT_STARTED, LOOP_FAILED, BROKE] {
            assert!(said.ends_with('.'));
        }
    }

    /// Every step in both themes, drawn off the screen into files to be
    /// looked at: `BROKEY_SHOTS=<folder> cargo test -p brokey -- --ignored
    /// draws_every_step`.
    #[test]
    #[ignore = "draws pictures to look at; needs BROKEY_SHOTS"]
    fn draws_every_step() {
        use super::super::steps;
        let folder = std::path::PathBuf::from(std::env::var_os("BROKEY_SHOTS").unwrap());
        std::fs::create_dir_all(&folder).unwrap();
        let failed = steps::failure(steps::DECLINED, Purpose::Update, true);
        let steps = [
            ("install-1-ready", Purpose::Install, Step::Ready),
            ("install-2-working", Purpose::Install, Step::Installing),
            (
                "install-3-done",
                Purpose::Install,
                Step::Installed("Brokey 0.2.0 is installed. It is in the Start menu.".into()),
            ),
            ("update-1-waiting", Purpose::Update, Step::WaitingForBrokey),
            ("update-2-another", Purpose::Update, Step::WaitingForAnother),
            ("update-3-asking", Purpose::Update, Step::AskingPermission),
            ("update-4-installing", Purpose::Update, Step::Installing),
            ("update-5-starting", Purpose::Update, Step::Starting),
            ("update-6-failed", Purpose::Update, failed),
        ];
        for (theme, palette) in [("dark", DARK), ("light", LIGHT)] {
            for (name, purpose, step) in &steps {
                let mut state = state(*purpose, Step::Ready);
                state.work = Some(Arc::new(|_| Step::Finished));
                state.show(step.clone());
                state.palette = palette;
                state.scale = 1.5;
                picture(&mut state, &folder.join(format!("{name}-{theme}.bmp")));
            }
        }
    }

    /// Draws one state at the size [`fit_to`] would give it, as a BMP.
    fn picture(state: &mut State, to: &std::path::Path) {
        use windows_sys::Win32::Graphics::Gdi::{
            BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS,
        };
        let width = state.px(size::WIDTH);
        // SAFETY: a memory context and a bitmap made, drawn on, read and
        // deleted here; the pixels are `width * height` whole words that live
        // as long as the bitmap.
        unsafe {
            let hdc = CreateCompatibleDC(std::ptr::null_mut());
            let body = font(state.px(size::BODY_TEXT), 400);
            let texts = texts_height(
                hdc,
                body,
                &state.step.line(),
                state.step.note(),
                width - state.px(size::MARGIN) * 2,
                state.px(size::SMALL_GAP),
            );
            DeleteObject(body);
            let height = content_height(state.scale, texts).max(state.px(size::HEIGHT));
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: height,
                biPlanes: 1,
                biBitCount: 32,
                ..std::mem::zeroed()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(
                hdc,
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            );
            let old = SelectObject(hdc, bitmap);
            draw(state, hdc, width, height);
            let length = (width * height * 4) as usize;
            let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), length).to_vec();
            SelectObject(hdc, old);
            DeleteObject(bitmap);
            DeleteDC(hdc);

            let mut file = b"BM".to_vec();
            file.extend((54 + length as u32).to_le_bytes());
            file.extend([0; 4]);
            file.extend(54u32.to_le_bytes());
            file.extend(40u32.to_le_bytes());
            file.extend(width.to_le_bytes());
            file.extend(height.to_le_bytes());
            file.extend([1, 0, 32, 0]);
            file.extend([0; 24]);
            file.extend(pixels);
            std::fs::write(to, file).unwrap();
        }
    }

    /// **The dpi is never read before awareness is declared.**
    ///
    /// Windows answers 96 to a process that has not said it draws at the
    /// screen's own resolution, and `brokey.exe`'s manifest does not say so,
    /// so a read in the wrong order gives a scale of 1.0 on every screen and
    /// draws a two-thirds-size window that Windows then stretches. That is
    /// what this file did until it was reviewed. `screen_scale` declares
    /// awareness on its first line, and this asks Windows afterwards what it
    /// thinks this process is.
    #[test]
    fn asking_for_the_scale_declares_awareness_first() {
        use windows_sys::Win32::UI::HiDpi::{
            AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext,
        };

        let scale = screen_scale();
        assert!(scale > 0.0, "a scale is always a positive number");

        // SAFETY: both calls take and return an opaque context value and
        // touch nothing of this process but its own awareness setting.
        let aware = unsafe {
            AreDpiAwarenessContextsEqual(
                GetThreadDpiAwarenessContext(),
                DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
            )
        };
        assert_ne!(
            aware, 0,
            "screen_scale must declare system dpi awareness before it reads the dpi"
        );
    }
}
