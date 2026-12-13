//! Window pinning uses Windows Shell's undocumented virtual-desktop service.
use ::windows::core::GUID;
use std::ffi::c_void;
type Object = *mut *mut c_void;
type HResult = i32;
const SHELL: GUID = GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);
const SERVICE_PROVIDER: GUID = GUID::from_u128(0x6d5140c1_7436_11ce_8034_00aa006009fa);
const VIEW_COLLECTION: GUID = GUID::from_u128(0x1841c6d7_4f9d_42c0_af41_8747538f10e5);
const PINNED_SERVICE: GUID = GUID::from_u128(0xb5a399e7_1c87_46b8_88e9_fc5747b171bd);
const PINNED_INTERFACE: GUID = GUID::from_u128(0x4ce81583_1e4c_4632_a621_07a53543148f);
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> HResult;
    fn CoUninitialize();
    fn CoCreateInstance(
        class: *const GUID,
        outer: *mut c_void,
        context: u32,
        iid: *const GUID,
        object: *mut Object,
    ) -> HResult;
}
#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        key: isize,
        subkey: *const u16,
        name: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
    fn RegSetKeyValueW(
        key: isize,
        subkey: *const u16,
        name: *const u16,
        kind: u32,
        data: *const c_void,
        size: u32,
    ) -> i32;
}
const HKCU: isize = 0x80000001u32 as i32 as isize;
const SETTINGS_KEY: &str = "Software\\CodexSessionTray";
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub(crate) fn enabled() -> bool {
    read_enabled(SETTINGS_KEY, "AllVirtualDesktops")
}
pub(crate) fn auto_popup_enabled() -> bool {
    read_enabled(SETTINGS_KEY, "AutoPopup")
}
fn read_enabled(key: &str, name: &str) -> bool {
    let mut value = 1u32;
    let mut size = 4;
    let result = unsafe {
        RegGetValueW(
            HKCU,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            0x10,
            std::ptr::null_mut(),
            &mut value as *mut _ as _,
            &mut size,
        )
    };
    result != 0 || value != 0
}
pub(crate) fn save_enabled(enabled: bool) -> Result<(), String> {
    write_enabled(SETTINGS_KEY, "AllVirtualDesktops", enabled)
}
pub(crate) fn save_auto_popup(enabled: bool) -> Result<(), String> {
    write_enabled(SETTINGS_KEY, "AutoPopup", enabled)
}
fn write_enabled(key: &str, name: &str, enabled: bool) -> Result<(), String> {
    let value = u32::from(enabled);
    let result = unsafe {
        RegSetKeyValueW(
            HKCU,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            4,
            &value as *const _ as _,
            4,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(format!(
            "Could not save the setting (Windows error {result})."
        ))
    }
}
#[repr(C)]
struct UnknownVtable {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(Object) -> u32,
}
#[repr(C)]
struct ProviderVtable {
    base: UnknownVtable,
    query_service:
        unsafe extern "system" fn(Object, *const GUID, *const GUID, *mut Object) -> HResult,
}
#[repr(C)]
struct CollectionVtable {
    base: UnknownVtable,
    get_views: usize,
    get_views_order: usize,
    get_views_app: usize,
    get_view_for_hwnd: unsafe extern "system" fn(Object, isize, *mut Object) -> HResult,
}
#[repr(C)]
struct PinnedVtable {
    base: UnknownVtable,
    is_app_pinned: usize,
    pin_app: usize,
    unpin_app: usize,
    is_view_pinned: unsafe extern "system" fn(Object, Object, *mut i32) -> HResult,
    pin_view: unsafe extern "system" fn(Object, Object) -> HResult,
    unpin_view: unsafe extern "system" fn(Object, Object) -> HResult,
}
struct ComObject(Object);
impl Drop for ComObject {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let v = *self.0 as *const UnknownVtable;
                ((*v).release)(self.0);
            }
        }
    }
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
#[derive(Debug, PartialEq)]
pub(crate) enum ShellError {
    Failure(&'static str, HResult),
    Message(&'static str),
}
impl std::fmt::Display for ShellError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failure(operation, hr) => write!(
                f,
                "Windows virtual desktop {operation} failed (0x{:08X}).",
                *hr as u32
            ),
            Self::Message(message) => f.write_str(message),
        }
    }
}
impl ShellError {
    pub(crate) fn view_not_ready(&self) -> bool {
        matches!(self, Self::Failure("window lookup", hr) if *hr as u32 == 0x8002802b)
    }
}
fn check_at(hr: HResult, operation: &'static str) -> Result<(), ShellError> {
    if hr < 0 {
        Err(ShellError::Failure(operation, hr))
    } else {
        Ok(())
    }
}
unsafe fn query(provider: Object, service: &GUID, iid: &GUID) -> Result<ComObject, ShellError> {
    let v = *provider as *const ProviderVtable;
    let mut object = std::ptr::null_mut();
    check_at(
        ((*v).query_service)(provider, service, iid, &mut object),
        "service lookup",
    )?;
    if object.is_null() {
        return Err(ShellError::Message(
            "Windows virtual desktop service returned no interface.",
        ));
    }
    Ok(ComObject(object))
}
/// Returns the actual Shell pin state after applying the requested setting.
pub(crate) fn set_window_pinned(hwnd: isize, pinned: bool) -> Result<bool, ShellError> {
    window_pin_state(hwnd, Some(pinned))
}

fn window_pin_state(hwnd: isize, desired: Option<bool>) -> Result<bool, ShellError> {
    unsafe {
        check_at(
            CoInitializeEx(std::ptr::null_mut(), 2),
            "COM initialization",
        )?;
        let _apartment = Apartment;
        let mut raw = std::ptr::null_mut();
        check_at(
            CoCreateInstance(&SHELL, std::ptr::null_mut(), 4, &SERVICE_PROVIDER, &mut raw),
            "shell initialization",
        )?;
        if raw.is_null() {
            return Err(ShellError::Message("Windows Shell is unavailable."));
        }
        let provider = ComObject(raw);
        let collection = query(provider.0, &VIEW_COLLECTION, &VIEW_COLLECTION)?;
        let pins = query(provider.0, &PINNED_SERVICE, &PINNED_INTERFACE)?;
        let v = *collection.0 as *const CollectionVtable;
        let mut view = std::ptr::null_mut();
        check_at(
            ((*v).get_view_for_hwnd)(collection.0, hwnd, &mut view),
            "window lookup",
        )?;
        if view.is_null() {
            return Err(ShellError::Message(
                "The session window is not available to Windows Shell.",
            ));
        }
        let view = ComObject(view);
        let v = *pins.0 as *const PinnedVtable;
        let mut current = 0;
        check_at(
            ((*v).is_view_pinned)(pins.0, view.0, &mut current),
            "pin status",
        )?;
        if let Some(pinned) = desired.filter(|pinned| (current != 0) != *pinned) {
            check_at(
                if pinned {
                    ((*v).pin_view)(pins.0, view.0)
                } else {
                    ((*v).unpin_view)(pins.0, view.0)
                },
                "pin update",
            )?;
            check_at(
                ((*v).is_view_pinned)(pins.0, view.0, &mut current),
                "pin verification",
            )?;
        }
        if desired.is_some_and(|pinned| (current != 0) != pinned) {
            return Err(ShellError::Message(
                "Windows did not confirm the virtual desktop setting.",
            ));
        }
        Ok(current != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[link(name = "user32")]
    extern "system" {
        fn CreateWindowExW(
            ex: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: isize,
            menu: isize,
            instance: isize,
            param: isize,
        ) -> isize;
        fn DestroyWindow(hwnd: isize) -> i32;
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn RegDeleteTreeW(key: isize, subkey: *const u16) -> i32;
    }
    struct Window(isize);
    impl Drop for Window {
        fn drop(&mut self) {
            unsafe {
                DestroyWindow(self.0);
            }
        }
    }
    #[test]
    #[ignore = "requires an interactive Windows desktop and the real Windows Shell"]
    fn shell_confirms_pin_and_unpin_for_a_real_window() {
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Codex Tray virtual desktop test").as_ptr(),
                0x10cf0000,
                40,
                40,
                320,
                180,
                0,
                0,
                0,
                0,
            )
        };
        assert_ne!(hwnd, 0, "could not create test window");
        let _window = Window(hwnd);
        assert_eq!(set_window_pinned(hwnd, true), Ok(true));
        assert_eq!(set_window_pinned(hwnd, true), Ok(true));
        assert_eq!(set_window_pinned(hwnd, false), Ok(false));
        assert_eq!(set_window_pinned(hwnd, false), Ok(false));
    }

    #[test]
    #[ignore = "requires a running tray window on the same Windows desktop"]
    fn shell_confirms_actual_tray_window_is_pinned() {
        let hwnd: isize = std::env::var("CODEX_TRAY_TEST_HWND")
            .expect("set CODEX_TRAY_TEST_HWND")
            .parse()
            .expect("valid window handle");
        assert!(
            enabled(),
            "expected default all-desktops setting to be enabled"
        );
        assert_eq!(window_pin_state(hwnd, None), Ok(true));
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop and the real Windows Shell"]
    fn missing_shell_view_reports_the_specific_operation() {
        let error = window_pin_state(0, None).expect_err("a null window must not resolve");
        assert!(error.view_not_ready(), "unexpected error: {error}");
    }

    #[test]
    #[ignore = "requires a writable Windows user registry"]
    fn option_defaults_on_and_persists_both_choices() {
        let key = format!("Software\\CodexSessionTray\\Tests\\{}", std::process::id());
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                unsafe {
                    RegDeleteTreeW(HKCU, wide(&self.0).as_ptr());
                }
            }
        }
        let _cleanup = Cleanup(key.clone());
        for name in ["AllVirtualDesktops", "AutoPopup"] {
            assert!(read_enabled(&key, name));
            write_enabled(&key, name, false).unwrap();
            assert!(!read_enabled(&key, name));
            write_enabled(&key, name, true).unwrap();
            assert!(read_enabled(&key, name));
        }
    }
}
