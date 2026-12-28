//! Ask the Shell for the identity of a desktop app missing an explicit AppUserModelID.
use crate::util::take;
use std::ffi::c_void;
use std::path::Path;
use std::ptr::null_mut;
use windows::core::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName};

// Windows 8+ IApplicationResolver2. Bind only this IID: older versions have a different slot order.
const APP_RESOLVER: GUID = GUID::from_u128(0x660b90c8_73a9_4b58_8cae_355b7f55341b);

#[interface("de25675a-72de-44b4-9373-05170450c140")]
unsafe trait IApplicationResolver2: IUnknown {
    fn app_id_for_shortcut(&self, item: *mut c_void, id: *mut PWSTR) -> HRESULT;
    fn reserved2(&self) -> HRESULT;
    fn reserved3(&self) -> HRESULT;
    fn reserved4(&self) -> HRESULT;
    fn reserved5(&self) -> HRESULT;
    fn reserved6(&self) -> HRESULT;
    fn best_shortcut_and_app_id_for_app_path(&self, path: PCWSTR, shortcut: *mut *mut c_void, id: *mut PWSTR) -> HRESULT;
}

/// Last resort after the window and the pin: a single executable can host several identities.
pub(crate) fn resolve(exe: &str) -> Option<String> {
    let path = Path::new(exe);
    let ext = path.extension()?;
    let link = ext.eq_ignore_ascii_case("lnk");
    if !path.is_absolute() || (!link && !ext.eq_ignore_ascii_case("exe")) || exe.contains('\0') {
        return None;
    }
    let name = HSTRING::from(exe);
    let mut id = PWSTR::null();
    unsafe {
        let resolver: IApplicationResolver2 = CoCreateInstance(&APP_RESOLVER, None, CLSCTX_INPROC_SERVER).ok()?;
        let hr = if link {
            let item: IShellItem = SHCreateItemFromParsingName(&name, None).ok()?;
            resolver.app_id_for_shortcut(item.as_raw(), &mut id)
        } else {
            resolver.best_shortcut_and_app_id_for_app_path(PCWSTR(name.as_ptr()), null_mut(), &mut id)
        };
        let id = take(id);
        (hr.is_ok() && !id.is_empty() && !Path::new(&id).is_absolute()).then_some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn does_not_guess_an_identity_from_a_name_or_arguments() {
        for value in ["", "code.exe", "Microsoft.VisualStudioCode", r"C:\docs\file.txt", r"C:\app.exe --new", "C:\\a\0b.exe"] {
            assert_eq!(resolve(value), None);
        }
    }
}
