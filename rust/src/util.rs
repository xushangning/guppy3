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

/// A new Python str from Rust text (PyUnicode_FromFormat replacement).
pub unsafe fn py_str(s: &str) -> *mut PyObject {
    py::PyUnicode_FromStringAndSize(s.as_ptr().cast(), s.len() as isize)
}

/// The visitproc a C caller passed (bindgen's nullable form) as pyo3-ffi's
/// non-nullable form, for calling a type's tp_traverse.
pub unsafe fn visitproc_of(
    visit: Option<unsafe extern "C" fn(*mut PyObject, *mut std::ffi::c_void) -> std::ffi::c_int>,
) -> py::visitproc {
    visit.expect("NULL visitproc")
}

/// Py_VISIT for a function returning c_int: visit `op` if non-NULL and
/// return early on a non-zero result.
macro_rules! visit {
    ($visit:expr, $arg:expr, $op:expr) => {{
        let op = $op as *mut pyo3_ffi::PyObject;
        if !op.is_null() {
            let r = ($visit.expect("NULL visitproc"))(op, $arg);
            if r != 0 {
                return r;
            }
        }
    }};
}

/// The module state of a heapyc module object (NyModule_AssertState).
pub unsafe fn module_state(m: *mut PyObject) -> *mut crate::ffi::HeapycState {
    let state = py::PyModule_GetState(m);
    debug_assert!(!state.is_null(), "heapyc module without state");
    state.cast()
}

/// The heapyc module state of one of heapyc's types (NyType_AssertModuleState).
pub unsafe fn type_state(type_: *mut py::PyTypeObject) -> *mut crate::ffi::HeapycState {
    let module = py::PyType_GetModuleByDef(type_, (&raw mut crate::data::heapyc_def).cast());
    debug_assert!(!module.is_null(), "type does not belong to heapyc");
    module_state(module)
}
