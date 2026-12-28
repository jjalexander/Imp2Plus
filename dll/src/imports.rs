//! Reading a loaded module's headers and replacing entries in its import table, mostly in the game exe's.

use core::ffi::{CStr, c_char};
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::EXE;
use crate::win32::{GetModuleHandleA, GetProcAddress, PAGE_READWRITE, VirtualProtect};

/// # Safety
/// `at` must be readable and aligned.
pub unsafe fn read_u32(at: usize) -> u32 {
    // SAFETY: as the caller guarantees.
    unsafe { *(at as *const u32) }
}

/// Address of a loaded module's PE header.
///
/// # Safety
/// `base` must be the base of a loaded module.
pub unsafe fn nt_headers(base: usize) -> usize {
    // SAFETY: a loaded module starts with a DOS header, which holds the offset at 0x3c.
    base + unsafe { read_u32(base + 0x3c) } as usize
}

/// Makes the game call `hook` instead of a function it imports. `original` receives what the import
/// table held before, so that compatibility shims already installed there stay in effect. Returns whether the
/// game imports the function.
pub fn replace(dll: &CStr, name: &CStr, hook: usize, original: &AtomicUsize) -> bool {
    // SAFETY: the game exe is loaded at EXE.
    unsafe { replace_in(EXE.get(), dll, name, hook, original) }
}

/// The same for any module instead of the game exe.
///
/// # Safety
/// `module` must be the base of a loaded module.
pub unsafe fn replace_in(
    module: usize,
    dll: &CStr,
    name: &CStr,
    hook: usize,
    original: &AtomicUsize,
) -> bool {
    // SAFETY: the names are C strings.
    let exported = unsafe { GetProcAddress(GetModuleHandleA(dll.as_ptr()), name.as_ptr()) };
    original.store(exported, Ordering::Relaxed);
    // SAFETY: the module is loaded, so its import table is mapped and well formed.
    unsafe {
        let Some(entry) = find_entry(module, dll, name, exported) else { return false };
        original.store(*entry, Ordering::Relaxed);
        let mut protection = 0;
        VirtualProtect(entry as usize, size_of::<usize>(), PAGE_READWRITE, &raw mut protection);
        *entry = hook;
        VirtualProtect(entry as usize, size_of::<usize>(), protection, &raw mut protection);
    }
    true
}

/// Finds the import table entry for a function, by name if the exe still has the names, otherwise by
/// the function's address.
unsafe fn find_entry(base: usize, dll: &CStr, name: &CStr, exported: usize) -> Option<*mut usize> {
    // SAFETY: the caller passes the base of a loaded module. An import descriptor is 20 bytes: the
    // name table at 0, the DLL's name at 12 and the address table at 16, all relative to the base.
    unsafe {
        let mut descriptor = base + read_u32(nt_headers(base) + 0x80) as usize;
        while read_u32(descriptor + 12) != 0 {
            if same_text(base + read_u32(descriptor + 12) as usize, dll) {
                let names = read_u32(descriptor) as usize;
                let addresses = (base + read_u32(descriptor + 16) as usize) as *mut usize;
                let mut i = 0;
                while *addresses.add(i) != 0 {
                    let found = if names == 0 {
                        exported != 0 && *addresses.add(i) == exported
                    } else {
                        // The top bit marks an import by number; otherwise this is the offset of a
                        // two-byte hint followed by the name.
                        let by_name = read_u32(base + names + i * 4);
                        by_name >> 31 == 0 && same_text(base + by_name as usize + 2, name)
                    };
                    if found {
                        return Some(addresses.add(i));
                    }
                    i += 1;
                }
            }
            descriptor += 20;
        }
    }
    None
}

/// Whether the C string at an address has the given text, ignoring case. Function names that differ
/// only in case do not occur in the DLLs hooked here.
unsafe fn same_text(at: usize, text: &CStr) -> bool {
    let at = at as *const c_char;
    text.to_bytes_with_nul().iter().enumerate().all(|(i, expected)| {
        // SAFETY: the comparison stops at the first difference, so it never passes the string's end.
        unsafe { *at.add(i) as u8 }.eq_ignore_ascii_case(expected)
    })
}
