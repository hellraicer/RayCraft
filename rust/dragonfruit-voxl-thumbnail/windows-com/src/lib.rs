//! Windows COM DLL implementing `IThumbnailProvider` for the files RayCraft
//! (based on DragonFruit) writes: `.voxl` scenes and `.lumen` prints.
//!
//! The class is registered against every extension the provider answers for, but it
//! decides what a file is from its content — a stream arrives here without a path —
//! so the two lists have to stay in step: an extension the extractor handles and
//! this file does not register simply never gets asked.
//!
//! Build:
//!   cargo build --release -p dragonfruit-voxl-thumbnail-com
//!
//! Register the packaged copy, not the build output cargo relinks — see
//! platform/windows/register.ps1:
//!   regsvr32 ..\..\..\src-tauri\windows-resources\dragonfruit_voxl_thumbnail_com.dll
//!
//! Unregister:
//!   regsvr32 /u ..\..\..\src-tauri\windows-resources\dragonfruit_voxl_thumbnail_com.dll

#![allow(non_snake_case)]

use std::cell::RefCell;
use std::ffi::c_void;

use windows::core::{implement, GUID, HRESULT};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows::Win32::UI::Shell::PropertiesSystem::{
    IInitializeWithStream, IInitializeWithStream_Impl,
};
use windows::Win32::UI::Shell::*;
use windows_core::{IUnknown, Interface};

// ── COM class identifier ──────────────────────────────────────────────────
// The GUID is the provider's identity in the registry and must not change between
// RayCraft versions: an upgrade re-registers the same class in place.
// RayCraft uses its own GUID, distinct from DragonFruit's
// {8B4F2E3A-7C1D-4A5E-B9F0-6D2E8C3A1B5F}, so installing or uninstalling RayCraft
// never rewrites or deletes DragonFruit's provider class.
// {4BD52DE7-67AD-438E-B3FB-E49D244332D0}
const CLSID_THUMBNAIL_PROVIDER: GUID = GUID::from_u128(0x4BD52DE7_67AD_438E_B3FB_E49D244332D0);

// Thumbnail handler shell extension category
// {E357FCCD-A995-4576-B01F-234630154E96}
const CATID_THUMBNAIL_HANDLER: &str = "{E357FCCD-A995-4576-B01F-234630154E96}";

const CLSID_STR: &str = "{4BD52DE7-67AD-438E-B3FB-E49D244332D0}";

/// Under our own CLSID key: the handler that owned each shell key before RayCraft
/// registered (value name = key path below HKCU\Software\Classes). Restored on
/// unregister so a DragonFruit (or other) thumbnail provider keeps working.
const PREVIOUS_HANDLERS_SUBKEY: &str = "RayCraftPreviousHandlers";

/// The file types this provider registers for, as the declarations spell them.
///
/// Read from the same generated table the extractor dispatches on, so the registered
/// set cannot drift from the formats the reader knows: a plugin that declares a new
/// container is registered for it by this DLL without a change here.
fn supported_extensions() -> Vec<&'static str> {
    dragonfruit_voxl_thumbnail::declared_file_extensions()
}

/// The display name the shell shows for this handler.
const PROVIDER_NAME: &str = "RayCraft Thumbnail Provider";

// ── Global DLL module handle ──────────────────────────────────────────────
static mut G_MODULE: HINSTANCE = HINSTANCE(std::ptr::null_mut());

#[no_mangle]
unsafe extern "system" fn DllMain(
    hinst_dll: HINSTANCE,
    reason: u32,
    _reserved: *mut c_void,
) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        G_MODULE = hinst_dll;
    }
    TRUE
}

// ═══════════════════════════════════════════════════════════════════════════
// IThumbnailProvider + IInitializeWithStream
// ═══════════════════════════════════════════════════════════════════════════

#[implement(IThumbnailProvider, IInitializeWithStream)]
struct ThumbnailProvider {
    data: RefCell<Vec<u8>>,
}

impl ThumbnailProvider {
    fn new() -> Self {
        Self {
            data: RefCell::new(Vec::new()),
        }
    }
}

impl IInitializeWithStream_Impl for ThumbnailProvider_Impl {
    fn Initialize(&self, pstream: Option<&IStream>, _grfmode: u32) -> windows::core::Result<()> {
        let stream = pstream.ok_or(E_INVALIDARG)?;

        let mut all_data = Vec::new();
        let mut buf = [0u8; 65_536];
        loop {
            let mut read = 0u32;
            unsafe {
                let _ = stream.Read(
                    buf.as_mut_ptr() as *mut c_void,
                    buf.len() as u32,
                    Some(&mut read),
                );
            }
            if read == 0 {
                break;
            }
            all_data.extend_from_slice(&buf[..read as usize]);
        }

        *self.data.borrow_mut() = all_data;
        Ok(())
    }
}

impl IThumbnailProvider_Impl for ThumbnailProvider_Impl {
    fn GetThumbnail(
        &self,
        cx: u32,
        phbmp: *mut HBITMAP,
        pdwalpha: *mut WTS_ALPHATYPE,
    ) -> windows::core::Result<()> {
        let data = self.data.borrow();

        // Extract thumbnail PNG from VOXL
        let max = if cx > 0 && cx < 4096 { cx } else { 256 };
        let png_bytes = dragonfruit_voxl_thumbnail::extract_thumbnail_from_bytes_square(&data, max)
            .map_err(|_| windows::core::Error::from(E_FAIL))?;

        // Decode PNG → RGBA pixels
        let img = image::load_from_memory_with_format(&png_bytes, image::ImageFormat::Png)
            .map_err(|_| windows::core::Error::from(E_FAIL))?;
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();

        unsafe {
            // Create a DIB section
            let hdc = GetDC(HWND::default());
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32), // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0 as u32,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits: *mut c_void = std::ptr::null_mut();
            let hbitmap = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|_| windows::core::Error::from(E_FAIL))?;
            let _ = ReleaseDC(HWND::default(), hdc);

            if bits.is_null() {
                let _ = DeleteObject(hbitmap);
                return Err(E_FAIL.into());
            }

            // Copy RGBA → pre-multiplied BGRA
            let pixel_count = (w * h) as usize;
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, pixel_count * 4);
            let src = rgba.as_raw();
            for i in 0..pixel_count {
                let si = i * 4;
                let a = src[si + 3] as u16;
                dst[si] = ((src[si + 2] as u16 * a) / 255) as u8; // B
                dst[si + 1] = ((src[si + 1] as u16 * a) / 255) as u8; // G
                dst[si + 2] = ((src[si] as u16 * a) / 255) as u8; // R
                dst[si + 3] = src[si + 3]; // A
            }

            *phbmp = hbitmap;
            *pdwalpha = WTSAT_ARGB;
        }

        Ok(())
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// Class factory
// ═══════════════════════════════════════════════════════════════════════════

#[implement(IClassFactory)]
struct ThumbnailProviderFactory;

impl IClassFactory_Impl for ThumbnailProviderFactory_Impl {
    fn CreateInstance(
        &self,
        punkouter: Option<&IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut c_void,
    ) -> windows::core::Result<()> {
        if punkouter.is_some() {
            return Err(windows::core::Error::from(CLASS_E_NOAGGREGATION));
        }

        let provider = ThumbnailProvider::new();
        let unknown: IUnknown = provider.into();
        unsafe { unknown.query(riid, ppvobject) }.ok()
    }

    fn LockServer(&self, _flock: BOOL) -> windows::core::Result<()> {
        Ok(())
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// DLL exports
// ═══════════════════════════════════════════════════════════════════════════

#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if rclsid.is_null() || riid.is_null() || ppv.is_null() {
        return E_INVALIDARG;
    }
    *ppv = std::ptr::null_mut();

    if *rclsid != CLSID_THUMBNAIL_PROVIDER {
        return CLASS_E_CLASSNOTAVAILABLE;
    }

    let factory = ThumbnailProviderFactory;
    let unknown: IUnknown = factory.into();
    unknown.query(riid, ppv)
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}

// ── Self-registration ─────────────────────────────────────────────────────

#[no_mangle]
pub unsafe extern "system" fn DllRegisterServer() -> HRESULT {
    match register() {
        Ok(()) => S_OK,
        Err(e) => e.code(),
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllUnregisterServer() -> HRESULT {
    match unregister() {
        Ok(()) => S_OK,
        Err(_) => S_OK, // best-effort
    }
}

unsafe fn get_dll_path() -> windows::core::Result<String> {
    let mut buf = [0u16; 1024];
    let len = GetModuleFileNameW(G_MODULE, &mut buf);
    if len == 0 {
        return Err(windows::core::Error::from(E_FAIL));
    }
    Ok(String::from_utf16_lossy(&buf[..len as usize]))
}

// ── Registration (backup-aware) ────────────────────────────────────────────
//
// All shell keys live below HKCU\Software\Classes. Before a key is pointed at our
// CLSID, whatever handler owned it (typically DragonFruit's provider) is saved under
// our own CLSID key. Unregistering only touches keys that still point at our CLSID
// and puts the saved handler back if that class is still registered, so installing
// or removing RayCraft never breaks another program's thumbnails.

/// Minimal registry view, relative to HKCU\Software\Classes (in-memory in tests).
trait ClassesStore {
    fn get(&self, key: &str, name: Option<&str>) -> Option<String>;
    fn set(&mut self, key: &str, name: Option<&str>, data: &str) -> Result<(), ()>;
    fn delete_tree(&mut self, key: &str);
    /// Delete only the default value of `key`; the key itself goes only when it is
    /// then empty (no values, no subkeys). Shell keys are shared: whatever another
    /// program keeps there stays.
    fn delete_default_value(&mut self, key: &str);
    /// True when `clsid` has an InProcServer32 registration (HKCU or HKLM).
    fn clsid_available(&self, clsid: &str) -> bool;
}

/// Every shell key whose default value names the thumbnail handler.
fn handler_keys() -> Vec<String> {
    let mut keys = Vec::new();
    for ext in supported_extensions() {
        keys.push(format!("{ext}\\ShellEx\\{CATID_THUMBNAIL_HANDLER}"));
        keys.push(format!(
            "SystemFileAssociations\\{ext}\\ShellEx\\{CATID_THUMBNAIL_HANDLER}"
        ));
    }
    // A scene carries a ProgID of its own; a print file has none, and reaches the
    // provider through the two keys above.
    keys.push(format!("VoxlFile\\shellex\\{CATID_THUMBNAIL_HANDLER}"));
    keys
}

fn clsid_key() -> String {
    format!("CLSID\\{CLSID_STR}")
}

fn backup_key() -> String {
    format!("{}\\{PREVIOUS_HANDLERS_SUBKEY}", clsid_key())
}

fn is_ours(value: &str) -> bool {
    value.trim().eq_ignore_ascii_case(CLSID_STR)
}

fn register_in(store: &mut dyn ClassesStore, dll_path: &str) -> Result<(), ()> {
    let keys = handler_keys();
    // Save foreign handlers first. A re-registration (update) finds our own CLSID
    // and keeps the backup taken by the first install.
    let mut previous = Vec::new();
    for key in &keys {
        if let Some(cur) = store.get(key, None) {
            if !cur.trim().is_empty() && !is_ours(&cur) {
                previous.push((key.clone(), cur));
            }
        }
    }
    store.set(&clsid_key(), None, PROVIDER_NAME)?;
    let inproc = format!("{}\\InProcServer32", clsid_key());
    store.set(&inproc, None, dll_path)?;
    store.set(&inproc, Some("ThreadingModel"), "Apartment")?;
    for (key, value) in &previous {
        store.set(&backup_key(), Some(key), value)?;
    }
    for key in &keys {
        store.set(key, None, CLSID_STR)?;
    }
    Ok(())
}

fn unregister_in(store: &mut dyn ClassesStore) {
    for key in handler_keys() {
        let Some(cur) = store.get(&key, None) else { continue };
        if !is_ours(&cur) {
            // Someone else owns this key now: leave it alone.
            continue;
        }
        match store.get(&backup_key(), Some(&key)) {
            Some(prev) if !is_ours(&prev) && store.clsid_available(prev.trim()) => {
                let _ = store.set(&key, None, &prev);
            }
            _ => store.delete_default_value(&key),
        }
    }
    // Our class key also holds the backups; removing it removes only RayCraft data.
    store.delete_tree(&clsid_key());
}

/// The real HKCU\Software\Classes.
struct HkcuClasses(HKEY);

impl ClassesStore for HkcuClasses {
    fn get(&self, key: &str, name: Option<&str>) -> Option<String> {
        unsafe { read_registry_string(self.0, key, name) }
    }
    fn set(&mut self, key: &str, name: Option<&str>, data: &str) -> Result<(), ()> {
        unsafe { set_registry_value_in(self.0, key, name, data).map_err(|_| ()) }
    }
    fn delete_tree(&mut self, key: &str) {
        unsafe {
            let _ = delete_registry_tree(self.0, key);
        }
    }
    fn delete_default_value(&mut self, key: &str) {
        unsafe {
            delete_default_value_and_empty_key(self.0, key);
        }
    }
    fn clsid_available(&self, clsid: &str) -> bool {
        let sub = format!("CLSID\\{clsid}\\InProcServer32");
        unsafe {
            registry_key_exists(self.0, &sub)
                || registry_key_exists(HKEY_LOCAL_MACHINE, &format!("SOFTWARE\\Classes\\{sub}"))
        }
    }
}

unsafe fn register() -> windows::core::Result<()> {
    let dll_path = get_dll_path()?;

    // Use HKCU\SOFTWARE\Classes — no elevation required, works for per-user
    // Tauri NSIS default installMode is "currentUser", so we must not require admin.
    let hkcu_classes = open_or_create_hkcu_classes()?;
    let mut store = HkcuClasses(hkcu_classes);
    let result = register_in(&mut store, &dll_path);
    let _ = RegCloseKey(hkcu_classes);
    result.map_err(|_| windows::core::Error::from(E_FAIL))?;

    // Windows 11 (and hardened Win10) requires the CLSID to appear in the
    // "Approved" extensions list, otherwise Explorer silently ignores it.
    set_registry_value(
        HKEY_CURRENT_USER,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Shell Extensions\\Approved",
        Some(CLSID_STR),
        PROVIDER_NAME,
    )?;
    Ok(())
}

unsafe fn unregister() -> windows::core::Result<()> {
    if let Ok(hkcu_classes) = open_or_create_hkcu_classes() {
        let mut store = HkcuClasses(hkcu_classes);
        unregister_in(&mut store);
        let _ = RegCloseKey(hkcu_classes);
    }

    // Remove only our own value from the approved list.
    let approved_w: Vec<u16> =
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Shell Extensions\\Approved"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
    let mut hkey = HKEY::default();
    if RegOpenKeyW(
        HKEY_CURRENT_USER,
        windows::core::PCWSTR(approved_w.as_ptr()),
        &mut hkey,
    )
    .is_ok()
    {
        let name_w: Vec<u16> = CLSID_STR.encode_utf16().chain(std::iter::once(0)).collect();
        let _ = RegDeleteValueW(hkey, windows::core::PCWSTR(name_w.as_ptr()));
        let _ = RegCloseKey(hkey);
    }

    Ok(())
}

unsafe fn read_registry_string(root: HKEY, subkey: &str, name: Option<&str>) -> Option<String> {
    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let name_w: Option<Vec<u16>> =
        name.map(|n| n.encode_utf16().chain(std::iter::once(0)).collect());
    let name_ptr = match &name_w {
        Some(v) => windows::core::PCWSTR(v.as_ptr()),
        None => windows::core::PCWSTR::null(),
    };
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let status = RegGetValueW(
        root,
        windows::core::PCWSTR(subkey_w.as_ptr()),
        name_ptr,
        RRF_RT_REG_SZ,
        None,
        Some(buf.as_mut_ptr() as *mut c_void),
        Some(&mut size),
    );
    if status.is_err() {
        return None;
    }
    let chars = (size as usize / 2).min(buf.len());
    let end = buf[..chars].iter().position(|&c| c == 0).unwrap_or(chars);
    Some(String::from_utf16_lossy(&buf[..end]))
}

unsafe fn registry_key_exists(root: HKEY, subkey: &str) -> bool {
    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let mut hkey = HKEY::default();
    let ok = RegOpenKeyExW(
        root,
        windows::core::PCWSTR(subkey_w.as_ptr()),
        0,
        KEY_READ,
        &mut hkey,
    )
    .is_ok();
    if ok {
        let _ = RegCloseKey(hkey);
    }
    ok
}

#[cfg(test)]
mod registration_tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    const DF_CLSID: &str = "{8B4F2E3A-7C1D-4A5E-B9F0-6D2E8C3A1B5F}";

    #[derive(Default)]
    struct Mem {
        values: BTreeMap<(String, String), String>,
        keys: BTreeSet<String>,
    }

    impl Mem {
        fn norm(k: &str) -> String {
            k.to_ascii_lowercase()
        }
    }

    impl ClassesStore for Mem {
        fn get(&self, key: &str, name: Option<&str>) -> Option<String> {
            self.values
                .get(&(Self::norm(key), name.unwrap_or("").to_string()))
                .cloned()
        }
        fn set(&mut self, key: &str, name: Option<&str>, data: &str) -> Result<(), ()> {
            self.keys.insert(Self::norm(key));
            self.values
                .insert((Self::norm(key), name.unwrap_or("").to_string()), data.to_string());
            Ok(())
        }
        fn delete_tree(&mut self, key: &str) {
            let k = Self::norm(key);
            let prefix = format!("{k}\\");
            self.values
                .retain(|(p, _), _| p != &k && !p.starts_with(&prefix));
            self.keys.retain(|p| p != &k && !p.starts_with(&prefix));
        }
        fn delete_default_value(&mut self, key: &str) {
            let k = Self::norm(key);
            self.values.remove(&(k.clone(), String::new()));
            let prefix = format!("{k}\\");
            let in_use = self.values.keys().any(|(p, _)| p == &k)
                || self.keys.iter().any(|p| p.starts_with(&prefix));
            if !in_use {
                self.keys.remove(&k);
            }
        }
        fn clsid_available(&self, clsid: &str) -> bool {
            self.keys
                .contains(&Self::norm(&format!("CLSID\\{clsid}\\InProcServer32")))
        }
    }

    fn with_dragonfruit() -> Mem {
        let mut m = Mem::default();
        m.set(&format!("CLSID\\{DF_CLSID}"), None, "DragonFruit Thumbnail Provider").unwrap();
        m.set(&format!("CLSID\\{DF_CLSID}\\InProcServer32"), None, "df.dll").unwrap();
        for k in handler_keys() {
            m.set(&k, None, DF_CLSID).unwrap();
        }
        m
    }

    #[test]
    fn clsid_differs_from_dragonfruit() {
        assert!(!CLSID_STR.eq_ignore_ascii_case(DF_CLSID));
        assert_eq!(format!("{{{:?}}}", CLSID_THUMBNAIL_PROVIDER).to_ascii_uppercase(), CLSID_STR.to_ascii_uppercase());
    }

    #[test]
    fn install_then_uninstall_restores_dragonfruit() {
        let mut m = with_dragonfruit();
        register_in(&mut m, "rc.dll").unwrap();
        for k in handler_keys() {
            assert_eq!(m.get(&k, None).as_deref(), Some(CLSID_STR));
        }
        // Update: second registration must keep the original backup.
        register_in(&mut m, "rc.dll").unwrap();
        unregister_in(&mut m);
        for k in handler_keys() {
            assert_eq!(m.get(&k, None).as_deref(), Some(DF_CLSID), "{k}");
        }
        assert_eq!(m.get(&format!("CLSID\\{DF_CLSID}\\InProcServer32"), None).as_deref(), Some("df.dll"));
        assert!(m.get(&clsid_key(), None).is_none());
    }

    #[test]
    fn uninstall_without_previous_handler_removes_only_our_keys() {
        let mut m = Mem::default();
        register_in(&mut m, "rc.dll").unwrap();
        unregister_in(&mut m);
        assert!(m.values.is_empty(), "{:?}", m.values);
    }

    #[test]
    fn uninstall_leaves_keys_taken_over_by_someone_else() {
        let mut m = Mem::default();
        register_in(&mut m, "rc.dll").unwrap();
        // DragonFruit installed afterwards and took the keys.
        m.set(&format!("CLSID\\{DF_CLSID}\\InProcServer32"), None, "df.dll").unwrap();
        for k in handler_keys() {
            m.set(&k, None, DF_CLSID).unwrap();
        }
        unregister_in(&mut m);
        for k in handler_keys() {
            assert_eq!(m.get(&k, None).as_deref(), Some(DF_CLSID));
        }
    }

    #[test]
    fn uninstall_keeps_foreign_values_and_subkeys_in_handler_keys() {
        let mut m = Mem::default();
        register_in(&mut m, "rc.dll").unwrap();
        let keys = handler_keys();
        m.set(&keys[0], Some("ForeignSetting"), "x").unwrap();
        m.set(&format!("{}\\Foreign", keys[1]), None, "y").unwrap();
        unregister_in(&mut m);
        assert!(m.get(&keys[0], None).is_none(), "our default value is gone");
        assert_eq!(m.get(&keys[0], Some("ForeignSetting")).as_deref(), Some("x"));
        assert!(m.keys.contains(&Mem::norm(&keys[0])));
        assert!(m.get(&keys[1], None).is_none());
        assert_eq!(m.get(&format!("{}\\Foreign", keys[1]), None).as_deref(), Some("y"));
        assert!(!m.keys.contains(&Mem::norm(&keys[2])), "an empty handler key is removed");
    }

    #[test]
    fn stale_previous_handler_is_not_restored() {
        let mut m = with_dragonfruit();
        register_in(&mut m, "rc.dll").unwrap();
        // DragonFruit was uninstalled in between (its class is gone).
        m.delete_tree(&format!("CLSID\\{DF_CLSID}"));
        unregister_in(&mut m);
        for k in handler_keys() {
            assert!(m.get(&k, None).is_none());
        }
    }
}

unsafe fn open_or_create_hkcu_classes() -> windows::core::Result<HKEY> {
    let subkey_w: Vec<u16> = "SOFTWARE\\Classes"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut hkey = HKEY::default();
    RegCreateKeyW(
        HKEY_CURRENT_USER,
        windows::core::PCWSTR(subkey_w.as_ptr()),
        &mut hkey,
    )
    .ok()?;
    Ok(hkey)
}

/// Write a registry value under an already-opened key (hkcu_classes).
unsafe fn set_registry_value_in(
    root: HKEY,
    subkey: &str,
    value_name: Option<&str>,
    data: &str,
) -> windows::core::Result<()> {
    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let mut hkey = HKEY::default();
    RegCreateKeyW(root, windows::core::PCWSTR(subkey_w.as_ptr()), &mut hkey).ok()?;

    let value_w: Option<Vec<u16>> =
        value_name.map(|n| n.encode_utf16().chain(std::iter::once(0)).collect());
    let data_w: Vec<u16> = data.encode_utf16().chain(std::iter::once(0)).collect();
    let name_ptr = match &value_w {
        Some(v) => windows::core::PCWSTR(v.as_ptr()),
        None => windows::core::PCWSTR::null(),
    };
    RegSetValueExW(
        hkey,
        name_ptr,
        0,
        REG_SZ,
        Some(std::slice::from_raw_parts(
            data_w.as_ptr() as *const u8,
            data_w.len() * 2,
        )),
    )
    .ok()?;
    let _ = RegCloseKey(hkey);
    Ok(())
}

// ── Registry helpers ──────────────────────────────────────────────────────

unsafe fn set_registry_value(
    root: HKEY,
    subkey: &str,
    value_name: Option<&str>,
    data: &str,
) -> windows::core::Result<()> {
    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let mut hkey = HKEY::default();

    RegCreateKeyW(root, windows::core::PCWSTR(subkey_w.as_ptr()), &mut hkey).ok()?;

    let value_w: Option<Vec<u16>> =
        value_name.map(|n| n.encode_utf16().chain(std::iter::once(0)).collect());
    let data_w: Vec<u16> = data.encode_utf16().chain(std::iter::once(0)).collect();

    let name_ptr = match &value_w {
        Some(v) => windows::core::PCWSTR(v.as_ptr()),
        None => windows::core::PCWSTR::null(),
    };

    RegSetValueExW(
        hkey,
        name_ptr,
        0,
        REG_SZ,
        Some(std::slice::from_raw_parts(
            data_w.as_ptr() as *const u8,
            data_w.len() * 2,
        )),
    )
    .ok()?;

    let _ = RegCloseKey(hkey);
    Ok(())
}

/// Deletes the default value of `subkey`, then the key itself only if it holds no
/// other value and no subkey.
unsafe fn delete_default_value_and_empty_key(root: HKEY, subkey: &str) {
    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let mut hkey = HKEY::default();
    if RegOpenKeyExW(
        root,
        windows::core::PCWSTR(subkey_w.as_ptr()),
        0,
        KEY_READ | KEY_SET_VALUE,
        &mut hkey,
    )
    .is_err()
    {
        return;
    }
    let _ = RegDeleteValueW(hkey, windows::core::PCWSTR::null());
    let mut subkeys = 0u32;
    let mut values = 0u32;
    let info = RegQueryInfoKeyW(
        hkey,
        windows::core::PWSTR::null(),
        None,
        None,
        Some(&mut subkeys),
        None,
        None,
        Some(&mut values),
        None,
        None,
        None,
        None,
    );
    let _ = RegCloseKey(hkey);
    if info.is_ok() && subkeys == 0 && values == 0 {
        let _ = RegDeleteKeyW(root, windows::core::PCWSTR(subkey_w.as_ptr()));
    }
}

unsafe fn delete_registry_tree(root: HKEY, subkey: &str) -> windows::core::Result<()> {
    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    RegDeleteTreeW(root, windows::core::PCWSTR(subkey_w.as_ptr())).ok()
}
