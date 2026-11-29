//! Simple classifiers (from src/heapy/hv_cli.c).

use std::ffi::{c_char, c_int};
use std::mem::size_of;

use pyo3_ffi as py;
use pyo3_ffi::PyObject;

use crate::ffi::*;
use crate::guard::ffi_guard;

unsafe extern "C" fn hv_cli_none_classify(
    _ms: *mut HeapycState,
    _self: *mut PyObject,
    _arg: *mut PyObject,
) -> *mut PyObject {
    py::Py_NewRef(py::Py_None())
}

unsafe extern "C" fn hv_cli_none_le(_self: *mut PyObject, _a: *mut PyObject, _b: *mut PyObject) -> c_int {
    1
}

static mut HV_CLI_NONE_DEF: NyObjectClassifierDef = NyObjectClassifierDef {
    flags: 0,
    size: size_of::<NyObjectClassifierDef>() as c_int,
    name: c"cli_none".as_ptr() as *mut c_char,
    doc: c"classifier returning None".as_ptr() as *mut c_char,
    classify: Some(hv_cli_none_classify),
    memoized_kind: None,
    cmp_le: Some(hv_cli_none_le),
};

/// `HV.cli_none()`: classifier that classifies every object as None.
#[cfg_attr(ported = "hv_cli_none", no_mangle)]
pub unsafe extern "C" fn hv_cli_none(self_: *mut NyHeapViewObject, _args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        NyObjectClassifier_New((*self_).ms, self_.cast(), &raw mut HV_CLI_NONE_DEF)
    })
}
check_sig!(hv_cli_none: unsafe extern "C" fn(*mut NyHeapViewObject, *mut PyObject) -> *mut PyObject);
