//! The entry in the start menu.

use super::{IDENTITY, wide};
use std::path::Path;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{GUID, Interface, PCWSTR};

/// `System.AppUserModel.ID`: with it the taskbar puts the window and the entry together, and
/// notices show whose they are.
const ID: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };

pub fn write(link: &Path, program: &Path) -> crate::Result<()> {
    let make = || -> windows::core::Result<()> {
        let (to, at) = (wide(&program.display().to_string()), wide(&link.display().to_string()));
        // SAFETY: this thread uses COM only here, and all texts end with a zero and outlive
        // the calls that read them.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            shell.SetPath(PCWSTR(to.as_ptr()))?;
            shell.SetIconLocation(PCWSTR(to.as_ptr()), 0)?;
            let store: IPropertyStore = shell.cast()?;
            store.SetValue(&ID, &PROPVARIANT::from(IDENTITY))?;
            store.Commit()?;
            shell.cast::<IPersistFile>()?.Save(PCWSTR(at.as_ptr()), true)
        }
    };
    make().map_err(|e| format!("{}: {e}", link.display()))
}
