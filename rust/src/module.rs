//! Module-level functions of heapyc (from src/heapy/heapyc.c, xmemstats.c).

use pyo3_ffi::PyObject;

use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::util::{none, py_bool};

type ModuleFn = unsafe extern "C" fn(*mut PyObject, *mut PyObject) -> *mut PyObject;

/// `has_deferred_refcount(obj)`: always False on the GIL build.
#[cfg_attr(ported = "hp_has_deferred_refcount", no_mangle)]
pub unsafe extern "C" fn hp_has_deferred_refcount(_self: *mut PyObject, _op: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe { py_bool(false) })
}
check_sig!(hp_has_deferred_refcount: ModuleFn);

const RULE: &str = "======================================================================\n";

/// `xmemstats()`: print the memory statistics this system provides to stderr.
/// The C functions found at module init (xmemstats.c) print to C's stderr,
/// which is unbuffered like Rust's, so the output stays in order.
#[cfg_attr(ported = "hp_xmemstats", no_mangle)]
pub unsafe extern "C" fn hp_xmemstats(_self: *mut PyObject, _args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        if let Some(stats) = dlptr__PyObject_DebugMallocStats {
            eprint!("{RULE}Output from _PyObject_DebugMallocStats()\n\n");
            stats(stderr);
        }
        if let Some(stats) = dlptr_malloc_stats {
            eprint!("{RULE}Output from malloc_stats\n\n");
            stats();
        }
        if !dlptr__Py_RefTotal.is_null() {
            eprint!(
                "{RULE}Other statistics\n\nTotal reference count              =         {:12}\n",
                *dlptr__Py_RefTotal
            );
        }
        eprint!("{RULE}");
        none()
    })
}
check_sig!(hp_xmemstats: ModuleFn);
