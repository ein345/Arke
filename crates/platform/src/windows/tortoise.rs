//! TortoiseSVN and TortoiseGit share the TortoiseOverlays shell handlers. Ask the
//! registered handlers for both membership and artwork so the user's theme, path
//! exclusions and enabled statuses agree with Explorer.

use std::path::{Path, PathBuf};

use arke_core::wide;
use windows::Win32::Foundation::S_OK;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows::Win32::UI::Shell::IShellIconOverlayIdentifier;
use windows::core::{GUID, Interface, PCWSTR};

use super::{fileops::Com, icons, os_string_from_wide, read_reg_string, reg_subkeys};

fn identifiers() -> impl Iterator<Item = GUID> {
    const KEY: &str =
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\ShellIconOverlayIdentifiers";
    reg_subkeys(HKEY_LOCAL_MACHINE, KEY)
        .into_iter()
        .filter(|name| name.trim_start().starts_with("Tortoise"))
        .filter_map(|name| {
            let id = read_reg_string(HKEY_LOCAL_MACHINE, &format!(r"{KEY}\{name}"), "")?;
            GUID::try_from(id.trim_matches(['{', '}'])).ok()
        })
}

/// Registry-only check. No third-party code is loaded in the UI process.
pub fn installed() -> bool {
    identifiers().next().is_some()
}

struct Handler {
    overlay: IShellIconOverlayIdentifier,
    priority: i32,
    icon: (PathBuf, i32),
}

impl Handler {
    fn open(id: GUID) -> Option<Self> {
        // SAFETY: COM is initialized on this host thread and id is a valid CLSID.
        let overlay: IShellIconOverlayIdentifier =
            unsafe { CoCreateInstance(&raw const id, None, CLSCTX_INPROC_SERVER) }.ok()?;
        let mut file = [0; 520];
        let mut index = 0;
        let mut flags = 0;
        // SAFETY: all three outputs are writable and the slice supplies its own length.
        unsafe { overlay.GetOverlayInfo(&mut file, &raw mut index, &raw mut flags) }.ok()?;
        let end = file.iter().position(|&c| c == 0)?;
        // Disabled handlers can return S_FALSE and leave the buffer empty.
        let path = PathBuf::from(os_string_from_wide(&file[..end]));
        if !path.is_absolute() || !icons::is_local_disk(&path) {
            return None;
        }
        // SAFETY: this interface belongs to the current apartment.
        let priority = unsafe { overlay.GetPriority() }.unwrap_or(i32::MAX);
        Some(Self {
            overlay,
            priority,
            icon: (path, index),
        })
    }
}

/// Keep the interfaces in their apartment in the isolated shell host.
pub struct Overlays {
    handlers: Vec<Handler>,
    // Released after all interfaces.
    _com: Com,
}

impl Overlays {
    /// Load once per host, in Explorer's priority order (lowest number wins).
    pub fn load() -> Option<Self> {
        let com = Com::init().ok()?;
        let mut handlers: Vec<_> = identifiers().filter_map(Handler::open).collect();
        handlers.sort_by_key(|h| h.priority);
        (!handlers.is_empty()).then_some(Self {
            handlers,
            _com: com,
        })
    }

    /// The icon resource for this exact file or folder, if any. Avoid network paths,
    /// offline files, and items whose lower left corner already has a shortcut arrow.
    pub fn icon_for(&self, path: &Path) -> Option<(PathBuf, i32)> {
        if !path.is_absolute()
            || path.extension().is_some_and(icons::is_link_extension)
            || !icons::is_local_disk(path)
        {
            return None;
        }
        let wide = wide(path.as_os_str());
        let name = PCWSTR(wide.as_ptr());
        // SAFETY: name points at the NUL-terminated path, live until this function returns.
        let attrs = unsafe { GetFileAttributesW(name) };
        let skip = FILE_ATTRIBUTE_REPARSE_POINT.0
            | FILE_ATTRIBUTE_OFFLINE.0
            | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;
        if attrs == INVALID_FILE_ATTRIBUTES || attrs & skip != 0 {
            return None;
        }
        for handler in &self.handlers {
            let overlay = &handler.overlay;
            // The generated Result<()> wrapper loses the distinction between S_OK
            // (member) and S_FALSE (not a member). Keep the original HRESULT.
            // SAFETY: this is the interface's own vtable and name is live as above.
            let result = unsafe { (overlay.vtable().IsMemberOf)(overlay.as_raw(), name, attrs) };
            if result == S_OK {
                return Some(handler.icon.clone());
            }
        }
        None
    }
}
