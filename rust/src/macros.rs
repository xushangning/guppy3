//! Rust equivalents of C macros used by ported code. bindgen does not
//! translate function-like macros, so each one needed is written here once.

/// `Py_VISIT(op)`: call `visit(op, arg)` if `op` is non-NULL and return its
/// result from the enclosing function if it is non-zero.
#[allow(unused_macros)]
macro_rules! py_visit {
    ($op:expr, $visit:expr, $arg:expr) => {{
        let op = $op as *mut pyo3::ffi::PyObject;
        if !op.is_null() {
            let r = ($visit.expect("visitproc is NULL"))(op, $arg);
            if r != 0 {
                return r;
            }
        }
    }};
}
