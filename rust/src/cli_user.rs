//! User-defined classifier (from src/heapy/hv_cli_user.c).

use std::mem::offset_of;
use std::ptr::{null, null_mut};

use pyo3_ffi as py;
use pyo3_ffi::PyObject;

use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::hv_cli::{classifier_def, classify};
use crate::util::{new_ref, none, tuplelike_new, Owned, TupleLikeHead, TUPLELIKE_ITEMS};

#[repr(C)]
struct UserObject {
    head: TupleLikeHead,
    cond_cli: *mut NyObjectClassifierObject,
    cond_kind: *mut PyObject,
    classify: *mut PyObject,
    memoized_kind: *mut PyObject,
}
const _: () = assert!(offset_of!(UserObject, cond_cli) == TUPLELIKE_ITEMS);

unsafe extern "C" fn hv_cli_user_memoized_kind(_ms: *mut HeapycState, self_: *mut UserObject, kind: *mut PyObject) -> *mut PyObject {
    let mk = (*self_).memoized_kind;
    if mk != py::Py_None() && kind != py::Py_None() {
        py::PyObject_CallOneArg(mk, kind)
    } else {
        py::Py_NewRef(kind)
    }
}

/// None unless `cond_cli` classifies obj as `cond_kind`; then the result of
/// calling `classify(obj)`.
unsafe extern "C" fn hv_cli_user_classify(ms: *mut HeapycState, self_: *mut UserObject, obj: *mut PyObject) -> *mut PyObject {
    let s = &*self_;
    let kind = classify(ms, s.cond_cli, obj);
    if kind.is_null() {
        return null_mut();
    }
    let matches = Owned(kind).0 == s.cond_kind;
    if matches {
        py::PyObject_CallOneArg(s.classify, obj)
    } else {
        none()
    }
}

static mut HV_CLI_USER_DEF: NyObjectClassifierDef = classifier_def(
    c"cli_user_defined",
    c"user defined classifier",
    classify_fn!(hv_cli_user_classify, UserObject),
    Some(classify_fn!(hv_cli_user_memoized_kind, UserObject)),
    None,
);

/// `HV.cli_user_defined(cond_cli, cond_kind, classify, memoized_kind)`
#[cfg_attr(ported = "hv_cli_user_defined", no_mangle)]
pub unsafe extern "C" fn hv_cli_user_defined(self_: *mut NyHeapViewObject, args: *mut PyObject, kwds: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mut cond_cli: *mut NyObjectClassifierObject = null_mut();
        let mut cond_kind: *mut PyObject = null_mut();
        let mut classify: *mut PyObject = null_mut();
        let mut memoized_kind: *mut PyObject = null_mut();
        let kwlist = [c"cond_cli".as_ptr(), c"cond_kind".as_ptr(), c"classify".as_ptr(), c"memoized_kind".as_ptr(), null()];
        if py::PyArg_ParseTupleAndKeywords(
            args,
            kwds,
            c"O!OOO:user_defined".as_ptr(),
            kwlist.as_ptr(),
            (*(*self_).ms).ObjectClassifier_Type,
            &mut cond_cli as *mut _,
            &mut cond_kind as *mut _,
            &mut classify as *mut _,
            &mut memoized_kind as *mut _,
        ) == 0
        {
            return null_mut();
        }
        let s = tuplelike_new::<UserObject>();
        if s.is_null() {
            return null_mut();
        }
        (*s).cond_cli = new_ref(cond_cli);
        (*s).cond_kind = py::Py_NewRef(cond_kind);
        (*s).classify = py::Py_NewRef(classify);
        (*s).memoized_kind = py::Py_NewRef(memoized_kind);
        let r = NyObjectClassifier_New((*self_).ms, s.cast(), &raw mut HV_CLI_USER_DEF);
        py::Py_DECREF(s.cast());
        r
    })
}
check_sig!(hv_cli_user_defined: unsafe extern "C" fn(*mut NyHeapViewObject, *mut PyObject, *mut PyObject) -> *mut PyObject);
