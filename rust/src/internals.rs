//! Access to CPython 3.14 interpreter-state fields whose offsets can differ
//! between the headers we compile against and the running 3.14.x
//! (guppy.h's NYPTR_ADJ_INTEPSTATE / NYPTR_ADJUSTED, rootstate.c).

use std::mem::offset_of;

use crate::ffi::*;

/// Correction (bytes) for an interpreter-state field located relative to
/// `field_off` (its compile-time offset) at debug offset `dbg` at run time.
pub fn interp_adj(field_off: usize, dbg: u64) -> isize {
    dbg as isize - field_off as isize
}

/// NYPTR_ADJ_INTEPSTATE(_gil, gil_runtime_state): fields after `_gil`.
pub unsafe fn gil_adj() -> isize {
    interp_adj(
        offset_of!(_is, _gil),
        (*(&raw const _PyRuntime)).debug_offsets.interpreter_state.gil_runtime_state,
    )
}

/// NYPTR_ADJUSTED: `field` (a pointer into the interpreter state) moved by
/// `adj` bytes.
pub unsafe fn adjusted<T>(field: *mut T, adj: isize) -> *mut T {
    field.cast::<u8>().offset(adj).cast()
}

/// Byte correction for interpreter-state fields after `qsbr`, which grew by
/// a pointer between 3.14.3 and 3.14.4
/// (https://github.com/zhuyifei1999/guppy3/issues/53): computed from the
/// compile-time and run-time 3.14 micro versions.
pub fn qsbr_adj() -> isize {
    static ADJ: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
    *ADJ.get_or_init(|| {
        let built = (PY_VERSION_HEX >> 8) & 0xff;
        // SAFETY: reading CPython's version constant.
        let running = (unsafe { pyo3::ffi::Py_Version } >> 8) & 0xff;
        let step = std::mem::align_of::<u64>().max(std::mem::size_of::<*mut std::ffi::c_void>()) as isize;
        if built < 4 && running >= 4 {
            step // built without the larger qsbr, running with it
        } else if built >= 4 && running < 4 {
            -step
        } else {
            0
        }
    })
}
