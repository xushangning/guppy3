//! Compile-time check that a Rust function matches the C prototype bindgen
//! generated for the same symbol (from the C headers / src/heapy/port.h).
//!
//! `check_sig!(hv_cli_none: unsafe extern "C" fn(*mut NyHeapViewObject, *mut PyObject) -> *mut PyObject);`
//! fails to compile if either the Rust definition or the C prototype differs.
macro_rules! check_sig {
    ($name:ident : $ty:ty) => {
        const _: () = {
            let _rust: $ty = $name;
            let _c: $ty = crate::ffi::$name;
        };
    };
}
