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
