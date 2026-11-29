//! Relation objects (from src/heapy/hv_cli_rel.c); the type object and the
//! inrel classifier are still in C.

use std::ffi::{c_int, CString};
use std::ptr::{null, null_mut};

use pyo3_ffi as py;
use pyo3_ffi::{PyObject, PyTypeObject, Py_hash_t};

use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::util::py_bool;

/// `Relation(kind, relator)`: tp_new.
#[cfg_attr(ported = "rel_new", no_mangle)]
pub unsafe extern "C" fn rel_new(type_: *mut PyTypeObject, args: *mut PyObject, kwds: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mut kind: c_int = 0;
        let mut relator: *mut PyObject = null_mut();
        let kwlist = [c"kind".as_ptr(), c"relator".as_ptr(), null()];
        if py::PyArg_ParseTupleAndKeywords(
            args,
            kwds,
            c"iO:rel_new".as_ptr(),
            kwlist.as_ptr(),
            &mut kind as *mut c_int,
            &mut relator as *mut *mut PyObject,
        ) == 0
        {
            return null_mut();
        }
        if !(0 < kind && kind < NYHR_LIMIT as c_int) {
            let msg = CString::new(format!(
                "rel_new: Invalid relation kind: {kind}, must be > 0 and < {NYHR_LIMIT}."
            ))
            .unwrap();
            py::PyErr_SetString(py::PyExc_ValueError, msg.as_ptr());
            return null_mut();
        }
        NyRelation_SubTypeNew(type_, kind, relator)
    })
}
check_sig!(rel_new: unsafe extern "C" fn(*mut PyTypeObject, *mut PyObject, *mut PyObject) -> *mut PyObject);

/// tp_hash: hash of the relator mixed with the kind.
#[cfg_attr(ported = "rel_hash", no_mangle)]
pub unsafe extern "C" fn rel_hash(op: *mut NyRelationObject) -> Py_hash_t {
    ffi_guard(|| unsafe {
        let x = py::PyObject_Hash((*op).relator);
        if x == -1 {
            return -1;
        }
        match x ^ (*op).kind as Py_hash_t {
            -1 => -2,
            x => x,
        }
    })
}
check_sig!(rel_hash: unsafe extern "C" fn(*mut NyRelationObject) -> Py_hash_t);

/// tp_richcompare: by kind, then by relator.
#[cfg_attr(ported = "rel_richcompare", no_mangle)]
pub unsafe extern "C" fn rel_richcompare(v: *mut PyObject, w: *mut PyObject, op: c_int) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms: *mut HeapycState = NyType_AssertModuleState(py::Py_TYPE(v), &raw mut heapyc_def).cast();
        if py::PyObject_TypeCheck(v, (*ms).Relation_Type) == 0 || py::PyObject_TypeCheck(w, (*ms).Relation_Type) == 0 {
            return py::Py_NewRef(py::Py_NotImplemented());
        }
        let (vr, wr) = (&*v.cast::<NyRelationObject>(), &*w.cast::<NyRelationObject>());
        if vr.kind != wr.kind {
            let (a, b) = (vr.kind, wr.kind);
            let cmp = match op {
                py::Py_LT => a < b,
                py::Py_LE => a <= b,
                py::Py_EQ => a == b,
                py::Py_NE => a != b,
                py::Py_GT => a > b,
                py::Py_GE => a >= b,
                _ => return null_mut(), // cannot happen
            };
            return py_bool(cmp);
        }
        py::PyObject_RichCompare(vr.relator, wr.relator, op)
    })
}
check_sig!(rel_richcompare: unsafe extern "C" fn(*mut PyObject, *mut PyObject, c_int) -> *mut PyObject);
