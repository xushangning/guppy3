//! Boundary between C and Rust: a panic must never unwind into C.

use std::any::Any;
use std::ffi::{c_int, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;

/// The value a C caller expects on error (with a Python exception set).
pub trait ErrorReturn {
    fn error_return() -> Self;
}

impl<T> ErrorReturn for *mut T {
    fn error_return() -> Self {
        ptr::null_mut()
    }
}

impl ErrorReturn for c_int {
    fn error_return() -> Self {
        -1
    }
}

impl ErrorReturn for usize {
    fn error_return() -> Self {
        usize::MAX
    }
}

impl ErrorReturn for isize {
    fn error_return() -> Self {
        -1
    }
}

fn panic_message(p: &(dyn Any + Send)) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// Run `f`; if it panics, raise `SystemError` and return the C error value.
pub fn ffi_guard<R: ErrorReturn>(f: impl FnOnce() -> R) -> R {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(p) => {
            let msg = CString::new(format!("panic in heapyc (Rust): {}", panic_message(&*p)))
                .unwrap_or_else(|_| CString::new("panic in heapyc (Rust)").unwrap());
            // SAFETY: C callers hold the GIL; msg is a valid C string.
            unsafe { pyo3::ffi::PyErr_SetString(pyo3::ffi::PyExc_SystemError, msg.as_ptr()) };
            R::error_return()
        }
    }
}
