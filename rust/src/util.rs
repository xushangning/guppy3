//! Small helpers shared by the ported modules.

use std::mem::{offset_of, size_of};

use pyo3_ffi as py;
use pyo3_ffi::{PyObject, PyVarObject, Py_hash_t};

use crate::ffi::PyTupleObject;

/// Owned reference released on drop (Py_CLEAR at scope exit).
pub struct Owned(pub *mut PyObject);

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { py::Py_XDECREF(self.0) };
    }
}

/// Cast a Rust visit callback taking a typed argument to the C `visitproc`.
macro_rules! as_visitproc {
    ($f:expr, $arg:ty) => {
        Some(std::mem::transmute::<
            unsafe extern "C" fn(*mut pyo3_ffi::PyObject, *mut $arg) -> std::ffi::c_int,
            unsafe extern "C" fn(*mut pyo3_ffi::PyObject, *mut std::ffi::c_void) -> std::ffi::c_int,
        >($f))
    };
}

/// A NUL-terminated `const char name[]` exported for the C code (docstrings
/// referenced from method tables that are still in C).
macro_rules! c_string_symbol {
    ($name:ident = $text:expr) => {
        #[no_mangle]
        pub static $name: [u8; $text.len() + 1] = {
            let src = $text.as_bytes();
            let mut out = [0u8; $text.len() + 1];
            let mut i = 0;
            while i < src.len() {
                out[i] = src[i];
                i += 1;
            }
            out
        };
    };
}

/// Header of a "tuple-like" struct (NYTUPLELIKE_HEAD): a tuple whose items
/// are given names. Allocated with PyTuple_New, so tuple dealloc releases
/// the fields.
#[repr(C)]
pub struct TupleLikeHead {
    pub ob_base: PyVarObject,
    pub ob_hash: Py_hash_t,
}

/// Offset where the named fields must start (NYTUPLELIKE_ASSERT).
pub const TUPLELIKE_ITEMS: usize = offset_of!(PyTupleObject, ob_item);
const _: () = assert!(size_of::<TupleLikeHead>() == TUPLELIKE_ITEMS);

/// NYTUPLELIKE_NEW(T): a tuple with one item per pointer field of T.
pub unsafe fn tuplelike_new<T>() -> *mut T {
    let n = (size_of::<T>() - size_of::<PyTupleObject>()) / size_of::<*mut PyObject>() + 1;
    py::PyTuple_New(n as isize).cast()
}

/// Py_NewRef for any object pointer type.
pub unsafe fn new_ref<T>(p: *mut T) -> *mut T {
    py::Py_NewRef(p.cast()).cast()
}

/// Py_RETURN_NONE / True / False.
pub unsafe fn none() -> *mut PyObject {
    py::Py_NewRef(py::Py_None())
}
pub unsafe fn py_bool(b: bool) -> *mut PyObject {
    py::Py_NewRef(if b { py::Py_True() } else { py::Py_False() })
}
