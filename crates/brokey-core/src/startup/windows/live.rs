//! The live machine, read and never written: the registry through
//! `windows-registry`, files through `std::fs`, a program's signature through
//! `WinVerifyTrust` and its version resource through `GetFileVersionInfoW`,
//! scheduled tasks through the Task Scheduler's COM interface and Store
//! apps' startup tasks through the Windows Runtime's `PackageManager`.
//! Nothing here starts a program.

use super::super::view::{
    Broad, FileInfo, Processes, RegValue, ServiceInfo, StartupFolder, StartupView, StoreTask,
    TaskInfo, VersionInfo,
};
use super::{manifest_startup_tasks, split_args};
use crate::cleanup::view::{Hive, Listed, ViewError};
use crate::sources::windows::shortcut;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";
/// `ERROR_FILE_NOT_FOUND` and `ERROR_PATH_NOT_FOUND` as HRESULTs.
const NOT_FOUND: [i32; 2] = [0x8007_0002_u32 as i32, 0x8007_0003_u32 as i32];
/// No text file the readers want is larger than this.
const MAX_TEXT: u64 = 256 * 1024;

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// This machine, as the signed-in user may read it.
pub struct LiveStartupView {
    signers: RefCell<HashMap<PathBuf, Option<String>>>,
    versions: RefCell<HashMap<PathBuf, Option<VersionInfo>>>,
    /// The running processes, taken once.
    processes: RefCell<Option<Option<Processes>>>,
}

impl Default for LiveStartupView {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveStartupView {
    pub fn new() -> LiveStartupView {
        LiveStartupView {
            signers: RefCell::new(HashMap::new()),
            versions: RefCell::new(HashMap::new()),
            processes: RefCell::new(None),
        }
    }
}

/// The Windows folder as the system reports it (`GetSystemWindowsDirectoryW`),
/// never from the environment, which the user can change.
pub fn windows_folder() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
    let mut buf = vec![0u16; 520];
    // SAFETY: the buffer and its length go together; the call writes at
    // most that many units and returns how many it wrote.
    let len = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
    (len > 0 && (len as usize) < buf.len())
        .then(|| PathBuf::from(std::ffi::OsString::from_wide(&buf[..len as usize])))
}

/// The folders that hold many packages' folders, as the shell reports
/// them: Program Files and its Common Files for both architectures,
/// ProgramData, the user's profile, `AppData\Local`, `AppData\Roaming` and
/// `AppData\Local\Programs`.
pub fn broad_known_folders() -> Vec<PathBuf> {
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_LocalAppData, FOLDERID_Profile, FOLDERID_ProgramData, FOLDERID_ProgramFiles,
        FOLDERID_ProgramFilesCommon, FOLDERID_ProgramFilesCommonX86, FOLDERID_ProgramFilesX86,
        FOLDERID_RoamingAppData, FOLDERID_UserProgramFiles,
    };
    [
        &FOLDERID_ProgramFiles,
        &FOLDERID_ProgramFilesX86,
        &FOLDERID_ProgramFilesCommon,
        &FOLDERID_ProgramFilesCommonX86,
        &FOLDERID_ProgramData,
        &FOLDERID_Profile,
        &FOLDERID_LocalAppData,
        &FOLDERID_RoamingAppData,
        &FOLDERID_UserProgramFiles,
    ]
    .into_iter()
    .filter_map(known_folder)
    .collect()
}

/// A path as the process list compares it: lower case, backslashes.
fn image_key(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

/// Every running process, through a Toolhelp snapshot: its image path from
/// `QueryFullProcessImageNameW` where this user may ask, and otherwise the
/// file name the snapshot gives, so a process that will not say where it
/// runs from makes the answer unknown rather than "no".
fn process_images() -> Option<Processes> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    // SAFETY: every handle opened here is closed on the path that opened it,
    // and the buffers' lengths go with them into each call.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut out = Processes::default();
        let mut more = Process32FirstW(snap, &mut entry) != 0;
        while more {
            let pid = entry.th32ProcessID;
            let mut path = None;
            if pid != 0 {
                let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if !process.is_null() {
                    let mut buf = [0u16; 1024];
                    let mut len = buf.len() as u32;
                    if QueryFullProcessImageNameW(
                        process,
                        PROCESS_NAME_WIN32,
                        buf.as_mut_ptr(),
                        &mut len,
                    ) != 0
                    {
                        path = Some(image_key(&String::from_utf16_lossy(&buf[..len as usize])));
                    }
                    CloseHandle(process);
                }
            }
            match path {
                Some(path) => {
                    out.paths.insert(path);
                }
                None => {
                    let name = &entry.szExeFile;
                    let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
                    out.opaque
                        .insert(String::from_utf16_lossy(&name[..len]).to_lowercase());
                }
            }
            more = Process32NextW(snap, &mut entry) != 0;
        }
        CloseHandle(snap);
        Some(out)
    }
}

fn open(hive: Hive, key: &str) -> Result<windows_registry::Key, ViewError> {
    let (root, path) = match hive {
        Hive::Hklm => (windows_registry::LOCAL_MACHINE, key.to_string()),
        Hive::Hkcu => (windows_registry::CURRENT_USER, key.to_string()),
        Hive::Hklm32 => (
            windows_registry::LOCAL_MACHINE,
            crate::cleanup::view::windows::wow6432(key),
        ),
    };
    root.open(&path).map_err(|e| {
        if NOT_FOUND.contains(&e.code().0) {
            ViewError::Missing(path)
        } else {
            ViewError::Unreadable(path)
        }
    })
}

fn reg_value(value: windows_registry::Value) -> RegValue {
    use windows_registry::Type;
    match value.ty() {
        Type::String => String::try_from(value)
            .map(RegValue::Sz)
            .unwrap_or(RegValue::Other),
        Type::ExpandString => String::try_from(value)
            .map(RegValue::ExpandSz)
            .unwrap_or(RegValue::Other),
        Type::U32 => u32::try_from(value)
            .map(RegValue::Dword)
            .unwrap_or(RegValue::Other),
        Type::Bytes => RegValue::Binary(value.to_vec()),
        _ => RegValue::Other,
    }
}

fn known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;
    let mut out: windows_sys::core::PWSTR = std::ptr::null_mut();
    // SAFETY: `out` is written by the call and freed with the allocator it
    // documents, on every path where it was set.
    unsafe {
        let hr = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut out);
        let path = if hr >= 0 && !out.is_null() {
            let len = (0..).take_while(|&i| *out.add(i) != 0).count();
            Some(PathBuf::from(std::ffi::OsString::from_wide(
                std::slice::from_raw_parts(out, len),
            )))
        } else {
            None
        };
        if !out.is_null() {
            CoTaskMemFree(out as *const _);
        }
        path
    }
}

/// UTF-16 with a byte order mark, as `scripts.ini` is written, or UTF-8.
fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes))
            .into_owned()
    }
}

/// An `@file.dll,-123` reference resolved to its text, or the text itself.
fn indirect(text: &str) -> Option<String> {
    use windows_sys::Win32::UI::Shell::SHLoadIndirectString;
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if !text.starts_with('@') {
        return Some(text.to_string());
    }
    let source = wide(text);
    let mut buf = vec![0u16; 1024];
    // SAFETY: both buffers live across the call and the length is the
    // output buffer's own. The module is loaded as a resource, not run.
    let hr = unsafe {
        SHLoadIndirectString(
            source.as_ptr(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            std::ptr::null(),
        )
    };
    if hr < 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len])).filter(|s| !s.trim().is_empty())
}

mod sign {
    //! Who signed a file, when the signature verifies: its own Authenticode
    //! signature, or the catalogue Windows signed it in, which is how
    //! Windows' own programs are signed. Revocation is not checked and
    //! nothing is fetched from the network.

    use super::wide;
    use std::path::Path;
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Security::Cryptography::Catalog::{
        CATALOG_INFO, CryptCATAdminAcquireContext2, CryptCATAdminCalcHashFromFileHandle2,
        CryptCATAdminEnumCatalogFromHash, CryptCATAdminReleaseCatalogContext,
        CryptCATAdminReleaseContext, CryptCATCatalogInfoFromContext,
    };
    use windows_sys::Win32::Security::Cryptography::{
        CERT_CONTEXT, CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW,
    };
    use windows_sys::Win32::Security::WinTrust::{
        WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_CATALOG_INFO, WINTRUST_DATA,
        WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_CATALOG, WTD_CHOICE_FILE,
        WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
        WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    /// The signer's simple display name when the signature verifies.
    pub fn verified(path: &Path) -> Option<String> {
        let path = wide(path);
        embedded(&path).or_else(|| catalogue(&path))
    }

    unsafe fn cert_name(cert: *const CERT_CONTEXT) -> Option<String> {
        let mut buf = vec![0u16; 512];
        // SAFETY: `cert` is a live certificate context; the buffer's length
        // is passed with it.
        let len = unsafe {
            CertGetNameStringW(
                cert,
                CERT_NAME_SIMPLE_DISPLAY_TYPE,
                0,
                std::ptr::null(),
                buf.as_mut_ptr(),
                buf.len() as u32,
            )
        };
        if len <= 1 {
            return None;
        }
        let text = String::from_utf16_lossy(&buf[..len as usize - 1]);
        Some(text).filter(|t| !t.trim().is_empty())
    }

    /// Run `WinVerifyTrust` over `data`, read the signer while the state is
    /// held, and close it.
    ///
    /// SAFETY: `data` must describe a subject whose pointers outlive the call.
    unsafe fn verify(data: &mut WINTRUST_DATA) -> Option<String> {
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let data_ptr = data as *mut WINTRUST_DATA as *mut core::ffi::c_void;
        // SAFETY: per the caller; the state is closed below on every path.
        unsafe {
            let status = WinVerifyTrust(std::ptr::null_mut(), &mut action, data_ptr);
            let name = if status == 0 {
                name_from_state(data.hWVTStateData)
            } else {
                None
            };
            data.dwStateAction = WTD_STATEACTION_CLOSE;
            WinVerifyTrust(std::ptr::null_mut(), &mut action, data_ptr);
            name
        }
    }

    unsafe fn name_from_state(state: HANDLE) -> Option<String> {
        // SAFETY: `state` is a live verification state; the provider data
        // and its signer chain belong to it and are only read.
        unsafe {
            let provider = WTHelperProvDataFromStateData(state);
            if provider.is_null() {
                return None;
            }
            let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
            if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
                return None;
            }
            let cert = (*(*signer).pasCertChain).pCert;
            if cert.is_null() {
                return None;
            }
            cert_name(cert)
        }
    }

    fn base_data() -> WINTRUST_DATA {
        // SAFETY: an all-zero WINTRUST_DATA is the documented starting point.
        let mut data: WINTRUST_DATA = unsafe { std::mem::zeroed() };
        data.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
        data.dwUIChoice = WTD_UI_NONE;
        data.fdwRevocationChecks = WTD_REVOKE_NONE;
        data.dwStateAction = WTD_STATEACTION_VERIFY;
        data.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL;
        data
    }

    fn embedded(path: &[u16]) -> Option<String> {
        let mut file = WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: path.as_ptr(),
            hFile: std::ptr::null_mut(),
            pgKnownSubject: std::ptr::null_mut(),
        };
        let mut data = base_data();
        data.dwUnionChoice = WTD_CHOICE_FILE;
        data.Anonymous.pFile = &mut file;
        // SAFETY: `file` and `path` outlive the call.
        unsafe { verify(&mut data) }
    }

    struct File(HANDLE);
    impl Drop for File {
        fn drop(&mut self) {
            // SAFETY: a handle this module opened and nothing else closes.
            unsafe { CloseHandle(self.0) };
        }
    }

    struct Admin(isize);
    impl Drop for Admin {
        fn drop(&mut self) {
            // SAFETY: a context acquired below and released once.
            unsafe { CryptCATAdminReleaseContext(self.0, 0) };
        }
    }

    fn catalogue(path: &[u16]) -> Option<String> {
        // SAFETY: every pointer handed over lives on this stack frame for
        // the duration of the call; handles are closed by their guards.
        unsafe {
            let handle = CreateFileW(
                path.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            );
            if handle == INVALID_HANDLE_VALUE {
                return None;
            }
            let file = File(handle);
            // Windows 10 and later catalogue their files by SHA-256; older
            // catalogues still in use are SHA-1, which a null algorithm is.
            let sha256 = wide("SHA256");
            for algorithm in [sha256.as_ptr(), std::ptr::null()] {
                if let Some(name) = in_catalogue(path, &file, algorithm) {
                    return Some(name);
                }
            }
            None
        }
    }

    unsafe fn in_catalogue(path: &[u16], file: &File, algorithm: *const u16) -> Option<String> {
        // SAFETY: as in `catalogue`.
        unsafe {
            let mut admin = 0isize;
            if CryptCATAdminAcquireContext2(
                &mut admin,
                std::ptr::null(),
                algorithm,
                std::ptr::null(),
                0,
            ) == 0
            {
                return None;
            }
            let admin = Admin(admin);
            let mut size = 0u32;
            CryptCATAdminCalcHashFromFileHandle2(
                admin.0,
                file.0,
                &mut size,
                std::ptr::null_mut(),
                0,
            );
            if size == 0 {
                return None;
            }
            let mut hash = vec![0u8; size as usize];
            if CryptCATAdminCalcHashFromFileHandle2(
                admin.0,
                file.0,
                &mut size,
                hash.as_mut_ptr(),
                0,
            ) == 0
            {
                return None;
            }
            let context = CryptCATAdminEnumCatalogFromHash(
                admin.0,
                hash.as_ptr(),
                size,
                0,
                std::ptr::null_mut(),
            );
            if context == 0 {
                return None;
            }
            let mut info: CATALOG_INFO = std::mem::zeroed();
            info.cbStruct = std::mem::size_of::<CATALOG_INFO>() as u32;
            let found = CryptCATCatalogInfoFromContext(context, &mut info, 0) != 0;
            let name = if found {
                let tag: String = hash.iter().map(|b| format!("{b:02X}")).collect();
                let tag = wide(tag);
                let mut catalog = WINTRUST_CATALOG_INFO {
                    cbStruct: std::mem::size_of::<WINTRUST_CATALOG_INFO>() as u32,
                    dwCatalogVersion: 0,
                    pcwszCatalogFilePath: info.wszCatalogFile.as_ptr(),
                    pcwszMemberTag: tag.as_ptr(),
                    pcwszMemberFilePath: path.as_ptr(),
                    hMemberFile: file.0,
                    pbCalculatedFileHash: hash.as_mut_ptr(),
                    cbCalculatedFileHash: size,
                    pcCatalogContext: std::ptr::null_mut(),
                    hCatAdmin: admin.0,
                };
                let mut data = base_data();
                data.dwUnionChoice = WTD_CHOICE_CATALOG;
                data.Anonymous.pCatalog = &mut catalog;
                verify(&mut data)
            } else {
                None
            };
            CryptCATAdminReleaseCatalogContext(admin.0, context, 0);
            name
        }
    }
}

/// A program's version resource: company, description and version.
fn version_of(path: &Path) -> Option<VersionInfo> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };
    let name = wide(path);
    // SAFETY: the buffer is sized by the first call and outlives every
    // pointer `VerQueryValueW` hands back into it. The file is read as data.
    unsafe {
        let mut ignored = 0u32;
        let size = GetFileVersionInfoSizeW(name.as_ptr(), &mut ignored);
        if size == 0 {
            return None;
        }
        let mut block = vec![0u8; size as usize];
        if GetFileVersionInfoW(name.as_ptr(), 0, size, block.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let query = |sub: &str| -> Option<(*const u8, u32)> {
            let sub = wide(sub);
            let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
            let mut len = 0u32;
            (VerQueryValueW(block.as_ptr().cast(), sub.as_ptr(), &mut ptr, &mut len) != 0
                && !ptr.is_null()
                && len > 0)
                .then_some((ptr as *const u8, len))
        };
        let mut languages: Vec<String> = Vec::new();
        if let Some((ptr, len)) = query(r"\VarFileInfo\Translation") {
            for i in 0..(len as usize / 4) {
                let p = ptr.add(i * 4) as *const u16;
                languages.push(format!(
                    "{:04x}{:04x}",
                    p.read_unaligned(),
                    p.add(1).read_unaligned()
                ));
            }
        }
        languages.extend(["040904b0".to_string(), "040904e4".to_string()]);
        let text = |field: &str| -> Option<String> {
            languages.iter().find_map(|lang| {
                let (ptr, len) = query(&format!(r"\StringFileInfo\{lang}\{field}"))?;
                let units = std::slice::from_raw_parts(ptr as *const u16, len as usize);
                let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
                let s = String::from_utf16_lossy(&units[..end]).trim().to_string();
                (!s.is_empty()).then_some(s)
            })
        };
        let info = VersionInfo {
            company: text("CompanyName"),
            description: text("FileDescription"),
            version: text("FileVersion"),
        };
        (info != VersionInfo::default()).then_some(info)
    }
}

/// The signed-in user's SID as text, `S-1-5-21-...`.
fn current_sid() -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    // SAFETY: the token is closed and the string freed on every path that
    // opened or allocated them; the buffer outlives the SID read from it.
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut size = 0u32;
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut size);
        // u64 keeps the buffer aligned for the TOKEN_USER read from it.
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let ok = size > 0
            && GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), size, &mut size) != 0;
        CloseHandle(token);
        if !ok {
            return None;
        }
        let user = buf.as_ptr() as *const TOKEN_USER;
        let mut text: windows_sys::core::PWSTR = std::ptr::null_mut();
        if ConvertSidToStringSidW((*user).User.Sid, &mut text) == 0 || text.is_null() {
            return None;
        }
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Some(sid)
    }
}

/// Who a task runs as, in the words Task Scheduler shows.
fn account_name(id: &str, me: &Me) -> String {
    match id.to_uppercase().as_str() {
        "S-1-5-18" => "SYSTEM".to_string(),
        "S-1-5-19" => "LOCAL SERVICE".to_string(),
        "S-1-5-20" => "NETWORK SERVICE".to_string(),
        "S-1-5-32-544" => "Administrators".to_string(),
        "S-1-5-32-545" => "Users".to_string(),
        "S-1-5-4" => "INTERACTIVE".to_string(),
        _ if me.is(id) => me.name.clone(),
        _ => id.to_string(),
    }
}

/// The signed-in user, by every name a task's principal may give.
struct Me {
    sid: Option<String>,
    user: String,
    name: String,
}

impl Me {
    fn new() -> Me {
        let user = std::env::var("USERNAME").unwrap_or_default();
        let domain = std::env::var("USERDOMAIN").unwrap_or_default();
        Me {
            sid: current_sid(),
            name: if domain.is_empty() {
                user.clone()
            } else {
                format!(r"{domain}\{user}")
            },
            user,
        }
    }

    fn is(&self, id: &str) -> bool {
        let id = id.trim();
        !id.is_empty()
            && (self
                .sid
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(id))
                || (!self.user.is_empty() && id.eq_ignore_ascii_case(&self.user))
                || (!self.user.is_empty() && id.eq_ignore_ascii_case(&self.name)))
    }
}

mod tasks {
    //! Every task this user may see, through `ITaskService`. COM is joined
    //! here and left again only if this is what joined it.

    use super::{Me, account_name};
    use crate::cleanup::view::Listed;
    use crate::startup::view::{TaskAction, TaskInfo, TaskTrigger, TriggerKind};
    use crate::startup::windows::ole_date_text;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::System::TaskScheduler::{
        IBootTrigger, IExecAction, ILogonTrigger, IRegisteredTask, ITaskFolder, ITaskService,
        TASK_ACTION_EXEC, TASK_ACTION_TYPE, TASK_ENUM_HIDDEN, TASK_TRIGGER_BOOT,
        TASK_TRIGGER_LOGON, TASK_TRIGGER_TYPE2, TaskScheduler,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::{BSTR, Interface};

    struct Apartment(bool);

    impl Drop for Apartment {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: paired with the successful `CoInitializeEx` on
                // this same thread that set the flag.
                unsafe { CoUninitialize() };
            }
        }
    }

    pub fn read() -> Listed<TaskInfo> {
        let mut out = Listed::default();
        // SAFETY: COM calls on this thread after it has joined an apartment;
        // every interface is released before the apartment guard, which was
        // made first and so drops last.
        unsafe {
            let _apartment = Apartment(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
            let service: ITaskService =
                match CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER) {
                    Ok(s) => s,
                    Err(_) => {
                        out.unreadable = 1;
                        return out;
                    }
                };
            let none = VARIANT::default();
            let Ok(root) = service
                .Connect(&none, &none, &none, &none)
                .and_then(|_| service.GetFolder(&BSTR::from("\\")))
            else {
                out.unreadable = 1;
                return out;
            };
            let me = Me::new();
            let mut pending: Vec<ITaskFolder> = vec![root];
            while let Some(folder) = pending.pop() {
                match folder.GetTasks(TASK_ENUM_HIDDEN.0) {
                    Ok(tasks) => {
                        let count = tasks.Count().unwrap_or(0);
                        for i in 1..=count {
                            match tasks
                                .get_Item(&VARIANT::from(i))
                                .and_then(|t| task(&t, &me))
                            {
                                Ok(info) => out.items.push(info),
                                Err(_) => out.unreadable += 1,
                            }
                        }
                    }
                    Err(_) => out.unreadable += 1,
                }
                match folder.GetFolders(0) {
                    Ok(folders) => {
                        let count = folders.Count().unwrap_or(0);
                        for i in 1..=count {
                            match folders.get_Item(&VARIANT::from(i)) {
                                Ok(f) => pending.push(f),
                                Err(_) => out.unreadable += 1,
                            }
                        }
                    }
                    Err(_) => out.unreadable += 1,
                }
            }
        }
        out
    }

    fn text(read: impl FnOnce(*mut BSTR) -> windows::core::Result<()>) -> Option<String> {
        let mut b = BSTR::new();
        read(&mut b).ok()?;
        let s = b.to_string();
        (!s.trim().is_empty()).then_some(s)
    }

    unsafe fn task(t: &IRegisteredTask, me: &Me) -> windows::core::Result<TaskInfo> {
        // SAFETY: per `read`.
        unsafe {
            let path = t.Path()?.to_string();
            let enabled = t.Enabled()?.as_bool();
            let definition = t.Definition()?;
            let mut info = TaskInfo {
                path,
                enabled,
                ..Default::default()
            };
            let triggers = definition.Triggers()?;
            let mut count = 0;
            triggers.Count(&mut count)?;
            for i in 1..=count {
                let Ok(trigger) = triggers.get_Item(i) else {
                    continue;
                };
                let mut on = Default::default();
                if trigger.Enabled(&mut on).is_ok() && !on.as_bool() {
                    continue;
                }
                let mut kind = TASK_TRIGGER_TYPE2::default();
                trigger.Type(&mut kind)?;
                let (kind, delay) = if kind == TASK_TRIGGER_LOGON {
                    let delay = trigger
                        .cast::<ILogonTrigger>()
                        .ok()
                        .and_then(|l| text(|b| l.Delay(b)));
                    (TriggerKind::Logon, delay)
                } else if kind == TASK_TRIGGER_BOOT {
                    let delay = trigger
                        .cast::<IBootTrigger>()
                        .ok()
                        .and_then(|l| text(|b| l.Delay(b)));
                    (TriggerKind::Boot, delay)
                } else {
                    (TriggerKind::Other, None)
                };
                info.triggers.push(TaskTrigger { kind, delay });
            }
            // Only a task that starts with the machine or the session is
            // worth the rest.
            if !info.triggers.iter().any(|t| t.kind != TriggerKind::Other) {
                return Ok(info);
            }
            let actions = definition.Actions()?;
            let mut count = 0;
            actions.Count(&mut count)?;
            for i in 1..=count {
                let Ok(action) = actions.get_Item(i) else {
                    continue;
                };
                let mut kind = TASK_ACTION_TYPE::default();
                if action.Type(&mut kind).is_err() || kind != TASK_ACTION_EXEC {
                    continue;
                }
                let Ok(exec) = action.cast::<IExecAction>() else {
                    continue;
                };
                info.actions.push(TaskAction {
                    path: text(|b| exec.Path(b)).unwrap_or_default(),
                    arguments: text(|b| exec.Arguments(b)).unwrap_or_default(),
                });
            }
            if let Ok(registration) = definition.RegistrationInfo() {
                info.author = text(|b| registration.Author(b));
            }
            if let Ok(principal) = definition.Principal() {
                let user = text(|b| principal.UserId(b));
                let group = text(|b| principal.GroupId(b));
                info.user_owned = user.as_deref().is_some_and(|u| me.is(u));
                info.run_as = user.or(group).map(|id| account_name(&id, me));
            }
            info.last_run = t.LastRunTime().ok().and_then(ole_date_text);
            if info.last_run.is_some() {
                info.last_result = t.LastTaskResult().ok();
            }
            Ok(info)
        }
    }
}

/// Every installed package's startup tasks, for the signed-in user.
fn store_tasks() -> Listed<StoreTask> {
    use windows::Management::Deployment::PackageManager;
    use windows::core::HSTRING;

    let mut out = Listed::default();
    let Ok(manager) = PackageManager::new() else {
        out.unreadable = 1;
        return out;
    };
    // An empty security id is the calling user, which needs no elevation.
    let Ok(found) = manager.FindPackagesByUserSecurityId(&HSTRING::new()) else {
        out.unreadable = 1;
        return out;
    };
    let text = |h: windows::core::Result<HSTRING>| -> Option<String> {
        h.ok()
            .map(|s| s.to_string().trim().to_string())
            .filter(|s| !s.is_empty() && !s.starts_with("ms-resource:") && !s.starts_with("@{"))
    };
    let mut seen = HashSet::new();
    for package in found {
        if package.IsFramework().unwrap_or(false) || package.IsResourcePackage().unwrap_or(false) {
            continue;
        }
        let Some(family) = package.Id().ok().and_then(|id| text(id.FamilyName())) else {
            continue;
        };
        let Some(dir) = text(package.InstalledPath()) else {
            continue;
        };
        let manifest = match std::fs::read(Path::new(&dir).join("AppxManifest.xml")) {
            Ok(xml) => xml,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                out.unreadable += 1;
                continue;
            }
        };
        let tasks = manifest_startup_tasks(&manifest);
        if tasks.is_empty() {
            continue;
        }
        let package_name = text(package.DisplayName());
        let publisher = text(package.PublisherDisplayName());
        for task in tasks {
            if !seen.insert((family.to_lowercase(), task.task_id.to_lowercase())) {
                continue;
            }
            out.items.push(StoreTask {
                family: family.clone(),
                task_id: task.task_id,
                display_name: task.display_name,
                package_name: package_name.clone(),
                publisher: publisher.clone(),
                exe: task.executable.map(|exe| Path::new(&dir).join(exe)),
                default_enabled: task.enabled,
            });
        }
    }
    out
}

impl StartupView for LiveStartupView {
    fn values(&self, hive: Hive, key: &str) -> Result<Vec<(String, RegValue)>, ViewError> {
        let opened = open(hive, key)?;
        let values = opened
            .values()
            .map_err(|_| ViewError::Unreadable(key.to_string()))?;
        Ok(values.map(|(name, v)| (name, reg_value(v))).collect())
    }

    fn subkeys(&self, hive: Hive, key: &str) -> Result<Vec<String>, ViewError> {
        let opened = open(hive, key)?;
        let names = opened
            .keys()
            .map_err(|_| ViewError::Unreadable(key.to_string()))?;
        Ok(names.collect())
    }

    fn folder(&self, which: StartupFolder) -> Option<PathBuf> {
        use windows_sys::Win32::UI::Shell::{
            FOLDERID_CommonStartup, FOLDERID_Documents, FOLDERID_Startup,
        };
        known_folder(match which {
            StartupFolder::User => &FOLDERID_Startup,
            StartupFolder::Common => &FOLDERID_CommonStartup,
            StartupFolder::Documents => &FOLDERID_Documents,
        })
    }

    fn list(&self, dir: &Path) -> Result<Vec<PathBuf>, ViewError> {
        let shown = || dir.display().to_string();
        let read = std::fs::read_dir(dir).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                ViewError::Missing(shown())
            } else {
                ViewError::Unreadable(shown())
            }
        })?;
        Ok(read
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()))
            .map(|e| e.path())
            .collect())
    }

    fn shortcut(&self, lnk: &Path) -> Option<(PathBuf, Vec<String>)> {
        let bytes = std::fs::read(lnk).ok()?;
        let link = shortcut::parse(&bytes, &shortcut::expand_environment)?;
        let target = link.target?;
        Some((PathBuf::from(target), split_args(&link.arguments)))
    }

    fn read_text(&self, path: &Path, max_lines: usize) -> Option<String> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() || meta.len() > MAX_TEXT {
            return None;
        }
        let text = decode(&std::fs::read(path).ok()?);
        Some(text.lines().take(max_lines).collect::<Vec<_>>().join("\n"))
    }

    /// A file, not a folder: `C:\Program Files` must not end a program's
    /// path when the program itself has gone.
    fn exists(&self, path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|m| m.is_file())
    }

    fn signer(&self, program: &Path) -> Option<String> {
        if let Some(known) = self.signers.borrow().get(program) {
            return known.clone();
        }
        // Only inside the Windows folder and Defender's does a signer decide
        // whose an entry is, and nothing shows it elsewhere yet. Verifying
        // costs up to half a second for a large program, so it is done only
        // where it counts, judged by the same places `windows_own` uses.
        let found = if self.places().signer_decides(program) {
            sign::verified(program)
        } else {
            None
        };
        self.signers
            .borrow_mut()
            .insert(program.to_path_buf(), found.clone());
        found
    }

    fn version_info(&self, program: &Path) -> Option<VersionInfo> {
        if let Some(known) = self.versions.borrow().get(program) {
            return known.clone();
        }
        let found = version_of(program);
        self.versions
            .borrow_mut()
            .insert(program.to_path_buf(), found.clone());
        found
    }

    /// Every key under `Services` with a `Type` and an `ImagePath`. The
    /// display name and description are resolved only for a service that
    /// will be listed, since each may load a module's resources.
    fn services(&self) -> Listed<ServiceInfo> {
        let mut out = Listed::default();
        let Ok(root) = windows_registry::LOCAL_MACHINE.open(SERVICES) else {
            out.unreadable = 1;
            return out;
        };
        let Ok(names) = root.keys() else {
            out.unreadable = 1;
            return out;
        };
        for name in names {
            let Ok(key) = root.open(&name) else {
                out.unreadable += 1;
                continue;
            };
            let (Ok(kind), Ok(image)) = (key.get_u32("Type"), key.get_string("ImagePath")) else {
                continue;
            };
            // A per-user service's instance (`CDPUserSvc_1a2b3`) is made from
            // its template, which is listed already.
            if kind & 0x80 != 0 {
                continue;
            }
            let start = key.get_u32("Start").unwrap_or(3);
            let was = key
                .get_string("BrokeyStartWas")
                .ok()
                .filter(|w| !w.is_empty());
            let is_driver = kind & 0x30 == 0;
            let listed = !is_driver && (start == 2 || (start == 3 && was.is_some()));
            let resolve = |value: &str| {
                listed
                    .then(|| key.get_string(value).ok())
                    .flatten()
                    .and_then(|t| indirect(&t))
            };
            out.items.push(ServiceInfo {
                display: resolve("DisplayName"),
                description: resolve("Description"),
                image,
                start,
                delayed: key.get_u32("DelayedAutostart").unwrap_or(0) == 1,
                was,
                account: key
                    .get_string("ObjectName")
                    .ok()
                    .filter(|a| !a.trim().is_empty()),
                is_driver,
                depends_on: key.get_multi_string("DependOnService").unwrap_or_default(),
                launch_protected: key.get_u32("LaunchProtected").unwrap_or(0) != 0,
                name,
            });
        }
        out
    }

    fn tasks(&self) -> Listed<TaskInfo> {
        tasks::read()
    }

    fn store_tasks(&self) -> Listed<StoreTask> {
        store_tasks()
    }

    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|v| !v.is_empty())
    }

    fn windows_folder(&self) -> Option<PathBuf> {
        windows_folder()
    }

    fn program_data(&self) -> Option<PathBuf> {
        known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_ProgramData)
    }

    fn program_files(&self) -> Option<PathBuf> {
        known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_ProgramFiles)
    }

    fn file_info(&self, path: &Path) -> Option<FileInfo> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_secs()).ok());
        Some(FileInfo {
            size: meta.len(),
            modified,
        })
    }

    fn read_head(&self, path: &Path, max_bytes: usize) -> Option<String> {
        use std::io::Read;
        let file = std::fs::File::open(path).ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        file.take(max_bytes as u64).read_to_end(&mut bytes).ok()?;
        Some(decode(&bytes))
    }

    fn running(&self, program: &Path) -> Option<bool> {
        let mut cached = self.processes.borrow_mut();
        cached
            .get_or_insert_with(process_images)
            .as_ref()?
            .running(program)
    }

    fn broad_folders(&self) -> Broad {
        Broad {
            windows: windows_folder(),
            exact: broad_known_folders(),
        }
    }

    /// Through the time zone's rules for that date, so a summer date gets
    /// summer time whatever today is.
    fn to_local(&self, utc_filetime: u64) -> Option<u64> {
        use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
        use windows_sys::Win32::System::Time::{
            FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
        };
        let utc = FILETIME {
            dwLowDateTime: utc_filetime as u32,
            dwHighDateTime: (utc_filetime >> 32) as u32,
        };
        // SAFETY: plain-data in and out parameters on this stack frame.
        unsafe {
            let mut system: SYSTEMTIME = std::mem::zeroed();
            let mut local: SYSTEMTIME = std::mem::zeroed();
            let mut out: FILETIME = std::mem::zeroed();
            (FileTimeToSystemTime(&utc, &mut system) != 0
                && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &system, &mut local) != 0
                && SystemTimeToFileTime(&local, &mut out) != 0)
                .then(|| u64::from(out.dwHighDateTime) << 32 | u64::from(out.dwLowDateTime))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_own_programs_are_signed_through_the_catalogue() {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let notepad = Path::new(&root).join(r"System32\notepad.exe");
        let svchost = Path::new(&root).join(r"System32\svchost.exe");
        let view = LiveStartupView::new();
        for program in [svchost, notepad] {
            if !program.exists() {
                continue;
            }
            let signer = view.signer(&program);
            assert!(
                signer
                    .as_deref()
                    .is_some_and(|s| s.starts_with("Microsoft")),
                "{} signed by {signer:?}",
                program.display()
            );
        }
    }

    #[test]
    fn a_file_with_no_signature_has_no_signer() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x.exe");
        std::fs::write(&file, b"MZ not really").unwrap();
        assert_eq!(LiveStartupView::new().signer(&file), None);
    }

    #[test]
    fn the_version_resource_names_the_company() {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let info = version_of(&Path::new(&root).join(r"System32\svchost.exe")).unwrap();
        assert!(info.company.unwrap().contains("Microsoft"));
    }
}
