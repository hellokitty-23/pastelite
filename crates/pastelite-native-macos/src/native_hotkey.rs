use pastelite_core::{HotkeyModifier, HotkeySpec};
use std::collections::HashMap;
use std::ffi::c_void;
use std::fmt;
use std::os::raw::c_int;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

type Callback = Arc<Mutex<Box<dyn FnMut() + Send + 'static>>>;

const CARBON_SHIFT_KEY: u32 = 512;
const CARBON_SUPER_KEY: u32 = 256;
const CARBON_ALT_KEY: u32 = 2048;
const CARBON_CONTROL_KEY: u32 = 4096;

static CALLBACKS: OnceLock<Mutex<HashMap<i32, Callback>>> = OnceLock::new();
static NEXT_HOTKEY_ID: AtomicI32 = AtomicI32::new(1);
static MANAGER_ACTIVE: AtomicBool = AtomicBool::new(false);

pub type Result<T> = std::result::Result<T, NativeHotkeyError>;

pub struct NativeHotkeyManager {
    event_handler_ref: *mut c_void,
    callback_token: *mut CallbackToken,
    active_hotkey: Option<ActiveHotkey>,
}

impl NativeHotkeyManager {
    pub fn new() -> Result<Self> {
        if MANAGER_ACTIVE.swap(true, Ordering::SeqCst) {
            return Err(NativeHotkeyError::ManagerAlreadyActive);
        }

        let callback_token = Box::into_raw(Box::new(CallbackToken));
        let event_handler_ref =
            unsafe { install_event_handler(carbon_hotkey_callback, callback_token.cast()) };

        if event_handler_ref.is_null() {
            unsafe {
                drop(Box::from_raw(callback_token));
            }
            MANAGER_ACTIVE.store(false, Ordering::SeqCst);
            return Err(NativeHotkeyError::InstallEventHandlerFailed);
        }

        Ok(Self {
            event_handler_ref,
            callback_token,
            active_hotkey: None,
        })
    }

    pub fn register<F>(&mut self, spec: &HotkeySpec, callback: F) -> Result<()>
    where
        F: FnMut() + Send + 'static,
    {
        self.unregister()?;

        let hotkey_id = NEXT_HOTKEY_ID.fetch_add(1, Ordering::Relaxed);
        let scan_code = key_to_scan_code(spec)
            .ok_or_else(|| NativeHotkeyError::UnsupportedKey(spec.key.clone()))?;
        let modifiers = modifiers_to_carbon_flags(spec);
        let callback: Callback = Arc::new(Mutex::new(Box::new(callback)));

        callback_registry()?.insert(hotkey_id, Arc::clone(&callback));

        let hotkey_ref =
            unsafe { register_hotkey(hotkey_id, modifiers as c_int, scan_code as c_int) };
        if hotkey_ref.is_null() {
            callback_registry()?.remove(&hotkey_id);
            return Err(NativeHotkeyError::RegisterHotkeyFailed {
                key: spec.key.clone(),
                modifiers,
            });
        }

        let active_hotkey = ActiveHotkey {
            id: hotkey_id,
            hotkey_ref,
        };
        self.active_hotkey = Some(active_hotkey);
        Ok(())
    }

    pub fn unregister(&mut self) -> Result<()> {
        let Some(active_hotkey) = self.active_hotkey.take() else {
            return Ok(());
        };

        callback_registry()?.remove(&active_hotkey.id);

        let status = unsafe { unregister_hotkey(active_hotkey.hotkey_ref) };
        if status != 0 {
            return Err(NativeHotkeyError::UnregisterHotkeyFailed(status));
        }

        Ok(())
    }
}

impl Drop for NativeHotkeyManager {
    fn drop(&mut self) {
        let _ = self.unregister();

        if !self.event_handler_ref.is_null() {
            unsafe {
                uninstall_event_handler(self.event_handler_ref);
            }
        }

        if !self.callback_token.is_null() {
            unsafe {
                drop(Box::from_raw(self.callback_token));
            }
        }

        MANAGER_ACTIVE.store(false, Ordering::SeqCst);
    }
}

#[derive(Debug)]
pub enum NativeHotkeyError {
    CallbackRegistryPoisoned,
    InstallEventHandlerFailed,
    ManagerAlreadyActive,
    RegisterHotkeyFailed { key: String, modifiers: u32 },
    UnregisterHotkeyFailed(c_int),
    UnsupportedKey(String),
}

impl fmt::Display for NativeHotkeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CallbackRegistryPoisoned => {
                write!(f, "native hotkey callback registry is poisoned")
            }
            Self::InstallEventHandlerFailed => {
                write!(f, "failed to install Carbon hotkey event handler")
            }
            Self::ManagerAlreadyActive => {
                write!(f, "only one NativeHotkeyManager can be active at a time")
            }
            Self::RegisterHotkeyFailed { key, modifiers } => write!(
                f,
                "failed to register Carbon hotkey for key `{key}` with modifiers `{modifiers}`"
            ),
            Self::UnregisterHotkeyFailed(status) => {
                write!(f, "failed to unregister Carbon hotkey, status `{status}`")
            }
            Self::UnsupportedKey(key) => write!(f, "unsupported Carbon hotkey key `{key}`"),
        }
    }
}

impl std::error::Error for NativeHotkeyError {}

#[derive(Debug)]
struct ActiveHotkey {
    id: i32,
    hotkey_ref: *mut c_void,
}

#[derive(Debug)]
struct CallbackToken;

type CallbackRegistryGuard<'a> = std::sync::MutexGuard<'a, HashMap<i32, Callback>>;

fn callback_registry<'a>() -> Result<CallbackRegistryGuard<'a>> {
    callbacks()
        .lock()
        .map_err(|_| NativeHotkeyError::CallbackRegistryPoisoned)
}

fn callbacks() -> &'static Mutex<HashMap<i32, Callback>> {
    CALLBACKS.get_or_init(|| Mutex::new(HashMap::new()))
}

unsafe extern "C" fn carbon_hotkey_callback(hotkey_id: c_int, _data: *mut c_void) {
    let callback = callbacks()
        .lock()
        .ok()
        .and_then(|registry| registry.get(&hotkey_id).cloned());

    if let Some(callback) = callback {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            if let Ok(mut handler) = callback.lock() {
                (handler.as_mut())();
            }
        }));
    }
}

fn modifiers_to_carbon_flags(spec: &HotkeySpec) -> u32 {
    spec.modifiers.iter().fold(0_u32, |flags, modifier| {
        flags
            | match modifier {
                HotkeyModifier::Shift => CARBON_SHIFT_KEY,
                HotkeyModifier::Command => CARBON_SUPER_KEY,
                HotkeyModifier::Option => CARBON_ALT_KEY,
                HotkeyModifier::Control => CARBON_CONTROL_KEY,
            }
    })
}

fn key_to_scan_code(spec: &HotkeySpec) -> Option<u32> {
    match spec.key.as_str() {
        "A" => Some(0x00),
        "S" => Some(0x01),
        "D" => Some(0x02),
        "F" => Some(0x03),
        "H" => Some(0x04),
        "G" => Some(0x05),
        "Z" => Some(0x06),
        "X" => Some(0x07),
        "C" => Some(0x08),
        "V" => Some(0x09),
        "B" => Some(0x0B),
        "Q" => Some(0x0C),
        "W" => Some(0x0D),
        "E" => Some(0x0E),
        "R" => Some(0x0F),
        "Y" => Some(0x10),
        "T" => Some(0x11),
        "1" => Some(0x12),
        "2" => Some(0x13),
        "3" => Some(0x14),
        "4" => Some(0x15),
        "6" => Some(0x16),
        "5" => Some(0x17),
        "9" => Some(0x19),
        "7" => Some(0x1A),
        "8" => Some(0x1C),
        "0" => Some(0x1D),
        "O" => Some(0x1F),
        "U" => Some(0x20),
        "I" => Some(0x22),
        "P" => Some(0x23),
        "Return" => Some(0x24),
        "L" => Some(0x25),
        "J" => Some(0x26),
        "K" => Some(0x28),
        "N" => Some(0x2D),
        "M" => Some(0x2E),
        "Tab" => Some(0x30),
        "Space" => Some(0x31),
        "Escape" => Some(0x35),
        "F1" => Some(0x7A),
        "F2" => Some(0x78),
        "F3" => Some(0x63),
        "F4" => Some(0x76),
        "F5" => Some(0x60),
        "F6" => Some(0x61),
        "F7" => Some(0x62),
        "F8" => Some(0x64),
        "F9" => Some(0x65),
        "F10" => Some(0x6D),
        "F11" => Some(0x67),
        "F12" => Some(0x6F),
        _ => None,
    }
}

type KeyCallback = unsafe extern "C" fn(c_int, *mut c_void);

#[link(name = "carbon_hotkey_binding", kind = "static")]
unsafe extern "C" {
    fn install_event_handler(cb: KeyCallback, data: *mut c_void) -> *mut c_void;
    fn uninstall_event_handler(handler_ref: *mut c_void) -> c_int;
    fn register_hotkey(id: i32, modifier: i32, key: i32) -> *mut c_void;
    fn unregister_hotkey(hotkey_ref: *mut c_void) -> c_int;
}
