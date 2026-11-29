//! Small helpers shared by the ported modules.

use pyo3::ffi as py;
use pyo3::ffi::PyObject;

/// Owned reference released on drop (Py_CLEAR at scope exit).
pub struct Owned(pub *mut PyObject);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: an owned reference (or NULL), released with the GIL held.
        unsafe { py::Py_XDECREF(self.0) };
    }
}

/// Py_RETURN_TRUE / Py_RETURN_FALSE.
pub unsafe fn py_bool(b: bool) -> *mut PyObject {
    py::Py_NewRef(if b { py::Py_True() } else { py::Py_False() })
}

/// A new Python str from Rust text (PyUnicode_FromFormat replacement).
pub unsafe fn py_str(s: &str) -> *mut PyObject {
    py::PyUnicode_FromStringAndSize(s.as_ptr().cast(), s.len() as isize)
}

/// The visitproc a C caller passed (bindgen's nullable form) as pyo3-ffi's
/// non-nullable form, for calling a type's tp_traverse.
pub unsafe fn visitproc_of(visit: Option<unsafe extern "C" fn(*mut PyObject, *mut std::ffi::c_void) -> std::ffi::c_int>) -> py::visitproc {
    visit.expect("NULL visitproc")
}

/// Py_VISIT for a function returning c_int: visit `op` if non-NULL and
/// return early on a non-zero result.
macro_rules! visit {
    ($visit:expr, $arg:expr, $op:expr) => {{
        let op = $op as *mut pyo3::ffi::PyObject;
        if !op.is_null() {
            let r = ($visit.expect("NULL visitproc"))(op, $arg);
            if r != 0 {
                return r;
            }
        }
    }};
}

// ---- pyo3 helpers ------------------------------------------------------------

use pyo3::prelude::*;
use pyo3::types::PyDict;

/// `dict.setdefault(key, default)` (PyDict_SetDefaultRef).
pub fn dict_setdefault<'py>(
    dict: &Bound<'py, PyDict>,
    key: &Bound<'py, PyAny>,
    default: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut result = std::ptr::null_mut();
    // SAFETY: live objects; on success `result` is a new reference.
    let r = unsafe { crate::ffi::PyDict_SetDefaultRef(dict.as_ptr(), key.as_ptr(), default.as_ptr(), &mut result) };
    if r == -1 {
        return Err(PyErr::fetch(dict.py()));
    }
    // SAFETY: as above.
    Ok(unsafe { Bound::from_owned_ptr(dict.py(), result) })
}

/// Memoize `kind` in `memo`: the value already stored for an equal key, or
/// `kind` itself, newly stored.
pub fn memo_kind<'py>(memo: &Bound<'py, PyDict>, kind: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    if cfg!(debug_assertions) {
        assert_immutable_builtin(kind);
    }
    dict_setdefault(memo, kind, kind)
}

/// Debug check that a memo key is one whose hash and equality run no
/// Python code (only builtin immutable types; NY_ASSERT_IMMUTABLE_BUILTIN).
pub fn assert_immutable_builtin(obj: &Bound<'_, PyAny>) {
    use pyo3::types::{PyBool, PyInt, PyString, PyTuple};
    if obj.is_none()
        || obj.is_exact_instance_of::<PyBool>()
        || obj.is_exact_instance_of::<PyInt>()
        || obj.is_exact_instance_of::<PyString>()
    {
        return;
    }
    let t = obj.get_type().as_type_ptr();
    let nodetuple = crate::nodetuple::nodetuple_type(obj.py()).map_or(std::ptr::null_mut(), |t| t.as_type_ptr());
    if t == nodetuple // its hash does not depend on its items' hashes
        || t == crate::sets::immnodeset_type()
    {
        return;
    }
    if let Ok(tuple) = obj.cast_exact::<PyTuple>() {
        for item in tuple.iter() {
            assert_immutable_builtin(&item);
        }
        return;
    }
    panic!("memo key of type {} may run Python code when hashed", obj.get_type().name().map(|n| n.to_string()).unwrap_or_default());
}
