//! Windhawk 1.7.3 C ABI bindings for pure-Rust mods.
//!
//! Resolves `InternalWh_*` functions dynamically from the already-loaded
//! `windhawk.dll` inside `explorer.exe`, eliminating compile-time `windhawk.lib`
//! and C++ runtime (`libc++.whl`, `libunwind.whl`, `windhawk-mod-shim.dll`)
//! dependencies.

use std::ffi::{c_char, c_void, CStr};
use std::ptr;
use std::sync::OnceLock;
use windows::core::{w, BOOL, PCSTR, PCWSTR};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

/// Populated by Windhawk's `LoadedMod` immediately after `LoadLibraryEx`.
#[no_mangle]
pub static mut InternalWhModPtr: *mut c_void = ptr::null_mut();

#[repr(C)]
pub struct WhSymbolString {
    pub string: *const u16,
    pub length: usize,
}

#[repr(C)]
pub struct WhSymbolHook {
    pub symbols: *const WhSymbolString,
    pub symbols_count: usize,
    pub p_original_function: *mut *mut c_void,
    pub hook_function: *mut c_void,
    pub optional: bool,
}

#[repr(C)]
pub struct WhHookSymbolsOptions {
    pub options_size: usize,
    pub symbol_server: PCWSTR,
    pub no_undecorated_symbols: BOOL,
    pub online_cache_url: PCWSTR,
}

#[repr(C)]
pub struct WhDisasmResult {
    pub length: usize,
    pub text: [c_char; 96],
}

impl Default for WhDisasmResult {
    fn default() -> Self {
        Self {
            length: 0,
            text: [0; 96],
        }
    }
}

impl WhDisasmResult {
    pub fn as_str(&self) -> &str {
        // Ensure safety even if buffer is not NUL-terminated.
        let bytes = unsafe {
            std::slice::from_raw_parts(self.text.as_ptr() as *const u8, self.text.len())
        };
        let len = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        std::str::from_utf8(&bytes[..len]).unwrap_or("")
    }
}

type IsLogEnabledFn = unsafe extern "C" fn(mod_ptr: *mut c_void) -> BOOL;
type LogFn = unsafe extern "C" fn(mod_ptr: *mut c_void, format: PCWSTR, args: *mut c_char);
type GetIntSettingFn =
    unsafe extern "C" fn(mod_ptr: *mut c_void, name: PCWSTR, args: *mut c_char) -> i32;
type HookSymbolsFn = unsafe extern "C" fn(
    mod_ptr: *mut c_void,
    module: HMODULE,
    hooks: *const WhSymbolHook,
    count: usize,
    options: *const WhHookSymbolsOptions,
) -> BOOL;
type DisasmFn =
    unsafe extern "C" fn(mod_ptr: *mut c_void, address: *mut c_void, result: *mut WhDisasmResult)
        -> BOOL;

struct WindhawkApi {
    is_log_enabled: IsLogEnabledFn,
    log: LogFn,
    get_int_setting: GetIntSettingFn,
    hook_symbols: HookSymbolsFn,
    disasm: DisasmFn,
}

static API: OnceLock<WindhawkApi> = OnceLock::new();

unsafe fn resolve_fn<T>(module: HMODULE, name: &CStr) -> Option<T> {
    let proc = GetProcAddress(module, PCSTR(name.as_ptr() as *const u8))?;
    Some(std::mem::transmute_copy(&proc))
}

/// Initializes the dynamic function table from the host `windhawk.dll`.
pub fn init_api() -> bool {
    if API.get().is_some() {
        return true;
    }
    unsafe {
        let Ok(module) = GetModuleHandleW(w!("windhawk.dll")) else {
            return false;
        };
        let Some(is_log_enabled) = resolve_fn(module, c"InternalWh_IsLogEnabled") else {
            return false;
        };
        let Some(log) = resolve_fn(module, c"InternalWh_Log") else {
            return false;
        };
        let Some(get_int_setting) = resolve_fn(module, c"InternalWh_GetIntSetting") else {
            return false;
        };
        let Some(hook_symbols) = resolve_fn(module, c"InternalWh_HookSymbols") else {
            return false;
        };
        let Some(disasm) = resolve_fn(module, c"InternalWh_Disasm") else {
            return false;
        };
        let _ = API.set(WindhawkApi {
            is_log_enabled,
            log,
            get_int_setting,
            hook_symbols,
            disasm,
        });
        true
    }
}

#[inline]
fn mod_ptr() -> *mut c_void {
    unsafe { InternalWhModPtr }
}

/// Logs a pre-formatted UTF-8 message via Windhawk's logger if logging is enabled.
pub fn wh_log(message: &str) {
    let Some(api) = API.get() else {
        return;
    };
    let ptr = mod_ptr();
    if ptr.is_null() {
        return;
    }
    unsafe {
        if !(api.is_log_enabled)(ptr).as_bool() {
            return;
        }
        // Escape '%' because LoadedMod::Log passes the string to _vsnwprintf_s.
        let escaped = message.replace('%', "%%");
        let wide: Vec<u16> = escaped.encode_utf16().chain(Some(0)).collect();
        let mut dummy_va: [u64; 4] = [0; 4];
        (api.log)(ptr, PCWSTR(wide.as_ptr()), dummy_va.as_mut_ptr() as *mut c_char);
    }
}

/// Reads an integer setting from the mod's Windhawk configuration.
pub fn wh_get_int_setting(name: &str) -> i32 {
    let Some(api) = API.get() else {
        return 0;
    };
    let ptr = mod_ptr();
    if ptr.is_null() {
        return 0;
    }
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let mut dummy_va: [u64; 4] = [0; 4];
    unsafe {
        (api.get_int_setting)(
            ptr,
            PCWSTR(wide.as_ptr()),
            dummy_va.as_mut_ptr() as *mut c_char,
        )
    }
}

/// Resolves and hooks symbols in `module` using Windhawk's native symbol hooker.
pub unsafe fn wh_hook_symbols(module: HMODULE, hooks: &[WhSymbolHook]) -> bool {
    let Some(api) = API.get() else {
        return false;
    };
    let ptr = mod_ptr();
    if ptr.is_null() {
        return false;
    }
    (api.hook_symbols)(ptr, module, hooks.as_ptr(), hooks.len(), ptr::null()).as_bool()
}

/// Disassembles one instruction at `address` using Windhawk's built-in Zydis engine.
pub unsafe fn wh_disasm(address: *mut c_void) -> Option<WhDisasmResult> {
    let api = API.get()?;
    let ptr = mod_ptr();
    if ptr.is_null() || address.is_null() {
        return None;
    }
    let mut result = WhDisasmResult::default();
    if (api.disasm)(ptr, address, &mut result).as_bool() {
        Some(result)
    } else {
        None
    }
}
