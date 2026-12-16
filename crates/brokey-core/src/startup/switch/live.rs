//! What a switch writes on this Windows machine: the registry, the Task
//! Scheduler and the service manager. [`super::apply`] has checked the entry
//! immediately before any of these is called.

use super::{ServiceChange, StartupWrite, service_change};
use crate::cleanup::view::Hive;
use crate::startup::view::ServiceInfo;
use std::path::Path;

const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";
/// What Brokey keeps in a service's own key when it switches it off.
const WAS: &str = "BrokeyStartWas";

pub struct LiveWrite;

fn root(hive: Hive) -> &'static windows_registry::Key {
    match hive {
        Hive::Hkcu => windows_registry::CURRENT_USER,
        Hive::Hklm | Hive::Hklm32 => windows_registry::LOCAL_MACHINE,
    }
}

fn could_not(what: &str, e: impl std::fmt::Display) -> String {
    format!("Brokey could not change {what}: {e}. Try again.")
}

impl StartupWrite for LiveWrite {
    fn set_approved(
        &mut self,
        hive: Hive,
        key: &str,
        value: &str,
        bytes: [u8; 12],
    ) -> Result<(), String> {
        let path = format!(r"{APPROVED}\{key}");
        root(hive)
            .create(&path)
            .and_then(|k| k.set_bytes(value, windows_registry::Type::Bytes, &bytes))
            .map_err(|e| could_not(&format!("the switch for {value}"), e))
    }

    fn set_task(&mut self, path: &str, on: bool) -> Result<(), String> {
        tasks::set_enabled(path, on).map_err(|e| could_not(&format!("the task {path}"), e))
    }

    fn set_service(&mut self, name: &str, on: bool) -> Result<(), String> {
        let key = windows_registry::LOCAL_MACHINE
            .options()
            .read()
            .write()
            .open(format!(r"{SERVICES}\{name}"))
            .map_err(|e| could_not(&format!("the service {name}"), e))?;
        let info = ServiceInfo {
            name: name.to_string(),
            start: key.get_u32("Start").unwrap_or(0),
            delayed: key.get_u32("DelayedAutostart").unwrap_or(0) == 1,
            was: key.get_string(WAS).ok(),
            ..Default::default()
        };
        let change = service_change(&info, on)?;
        // Off: what it was is kept before it changes, so a failure between
        // the two leaves something to switch back from.
        if let Some(was) = &change.was {
            key.set_string(WAS, was)
                .map_err(|e| could_not(&format!("the service {name}"), e))?;
        }
        services::configure(name, &change)
            .map_err(|e| could_not(&format!("the service {name}"), e))?;
        if change.was.is_none() {
            match key.remove_value(WAS) {
                Err(e) if e.code().0 != 0x8007_0002u32 as i32 => {
                    return Err(could_not(&format!("the service {name}"), e));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn set_store_task(&mut self, family: &str, task: &str, on: bool) -> Result<(), String> {
        // 2 is on; 1 is off by the user, which is what Settings writes.
        let path = format!(r"{}\{family}\{task}", crate::startup::windows::STORE_STATE);
        windows_registry::CURRENT_USER
            .create(&path)
            .and_then(|k| k.set_u32("State", if on { 2 } else { 1 }))
            .map_err(|e| could_not(&format!("the startup task of {family}"), e))
    }

    fn write_file(&mut self, _: &Path, _: Option<&str>) -> Result<(), String> {
        Err(super::NOT_SWITCHABLE.to_string())
    }
}

mod services {
    //! The service manager, so that the change is the one `services.msc`
    //! shows at once rather than only after a restart.

    use super::ServiceChange;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Services::{
        ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, OpenSCManagerW,
        OpenServiceW, SC_HANDLE, SC_MANAGER_CONNECT, SERVICE_CHANGE_CONFIG,
        SERVICE_CONFIG_DELAYED_AUTO_START_INFO, SERVICE_DELAYED_AUTO_START_INFO, SERVICE_NO_CHANGE,
    };

    struct Handle(SC_HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: a handle the service manager gave and nothing else
            // closes.
            unsafe { CloseServiceHandle(self.0) };
        }
    }

    fn last() -> std::io::Error {
        std::io::Error::last_os_error()
    }

    pub fn configure(name: &str, change: &ServiceChange) -> std::io::Result<()> {
        let wide: Vec<u16> = OsStr::new(name).encode_wide().chain([0]).collect();
        // SAFETY: plain Win32 calls with handles that are checked and closed
        // by `Handle`, and a NUL-terminated name that outlives them.
        unsafe {
            let manager = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
            if manager.is_null() {
                return Err(last());
            }
            let manager = Handle(manager);
            let service = OpenServiceW(manager.0, wide.as_ptr(), SERVICE_CHANGE_CONFIG);
            if service.is_null() {
                return Err(last());
            }
            let service = Handle(service);
            let null = std::ptr::null();
            if ChangeServiceConfigW(
                service.0,
                SERVICE_NO_CHANGE,
                change.start,
                SERVICE_NO_CHANGE,
                null,
                null,
                std::ptr::null_mut(),
                null,
                null,
                null,
                null,
            ) == 0
            {
                return Err(last());
            }
            if let Some(delayed) = change.delayed {
                let info = SERVICE_DELAYED_AUTO_START_INFO {
                    fDelayedAutostart: i32::from(delayed),
                };
                if ChangeServiceConfig2W(
                    service.0,
                    SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
                    (&info as *const SERVICE_DELAYED_AUTO_START_INFO).cast(),
                ) == 0
                {
                    return Err(last());
                }
            }
        }
        Ok(())
    }
}

mod tasks {
    //! A task's enabled bit, through `ITaskService`.

    use windows::Win32::Foundation::{VARIANT_FALSE, VARIANT_TRUE};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::System::TaskScheduler::{ITaskService, TaskScheduler};
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::BSTR;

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

    pub fn set_enabled(path: &str, on: bool) -> windows::core::Result<()> {
        // SAFETY: COM calls on this thread after it has joined an apartment;
        // every interface is released before the apartment guard, which was
        // made first and so drops last.
        unsafe {
            let _apartment = Apartment(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
            let service: ITaskService =
                CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            let none = VARIANT::default();
            service.Connect(&none, &none, &none, &none)?;
            let task = service
                .GetFolder(&BSTR::from("\\"))?
                .GetTask(&BSTR::from(path))?;
            task.SetEnabled(if on { VARIANT_TRUE } else { VARIANT_FALSE })
        }
    }
}
