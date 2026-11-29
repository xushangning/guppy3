//! First-matching-index classifier (from src/heapy/hv_cli_findex.c).

use std::ffi::c_int;
use std::mem::offset_of;
use std::ptr::null_mut;

use pyo3::ffi as py;
use pyo3::ffi::PyObject;

use crate::ffi::*;
#[allow(unused_imports)]
use crate::classifier::NyObjectClassifier_Compare;
#[allow(unused_imports)]
use crate::classifier::NyObjectClassifier_New;
#[allow(unused_imports)]
use crate::classifier::cli_cmp_as_int;
use crate::guard::ffi_guard;
use crate::hv_cli::{classifier_def, classify, memo_setdefault, memoized_kind};
use crate::util::{tuplelike_new, Owned, TupleLikeHead, TUPLELIKE_ITEMS};

#[repr(C)]
struct FindexObject {
    head: TupleLikeHead,
    alts: *mut PyObject,  // tuple of (classifier, kind, cmp-string)
    memo: *mut PyObject,
    kinds: *mut PyObject, // memoized kinds
    cmps: *mut PyObject,  // cmp as int
}
const _: () = assert!(offset_of!(FindexObject, alts) == TUPLELIKE_ITEMS);

unsafe extern "C" fn hv_cli_findex_memoized_kind(ms: *mut HeapycState, self_: *mut FindexObject, kind: *mut PyObject) -> *mut PyObject {
    memo_setdefault(ms, (*self_).memo, kind)
}

/// The index of the first alternative whose classifier matches obj (or the
/// number of alternatives if none does).
unsafe extern "C" fn hv_cli_findex_classify(ms: *mut HeapycState, self_: *mut FindexObject, obj: *mut PyObject) -> *mut PyObject {
    let s = &*self_;
    let numalts = py::PyTuple_GET_SIZE(s.alts);
    let mut i = 0;
    while i < numalts {
        let cli = py::PyTuple_GET_ITEM(py::PyTuple_GET_ITEM(s.alts, i), 0).cast::<NyObjectClassifierObject>();
        let cmpkind = py::PyTuple_GET_ITEM(s.kinds, i);
        let cmp = py::PyLong_AsLong(py::PyTuple_GET_ITEM(s.cmps, i));
        if cmp == -1 && !py::PyErr_Occurred().is_null() {
            return null_mut();
        }
        let kind = classify(ms, cli, obj);
        if kind.is_null() {
            return null_mut();
        }
        let r = NyObjectClassifier_Compare(cli, kind, cmpkind, cmp as c_int);
        py::Py_DECREF(kind);
        match r {
            -1 => return null_mut(),
            0 => i += 1,
            _ => break,
        }
    }
    let index = py::PyLong_FromSsize_t(i);
    if index.is_null() {
        return null_mut();
    }
    let ret = hv_cli_findex_memoized_kind(ms, self_, index);
    py::Py_DECREF(index);
    ret
}

unsafe extern "C" fn hv_cli_findex_le(_self: *mut PyObject, a: *mut PyObject, b: *mut PyObject) -> c_int {
    py::PyObject_RichCompareBool(a, b, py::Py_LE)
}

static mut HV_CLI_FINDEX_DEF: NyObjectClassifierDef = classifier_def(
    c"cli_findex",
    c"classifier returning index of matching kind",
    classify_fn!(hv_cli_findex_classify, FindexObject),
    Some(classify_fn!(hv_cli_findex_memoized_kind, FindexObject)),
    Some(hv_cli_findex_le),
);

unsafe fn type_error(msg: &std::ffi::CStr) -> *mut PyObject {
    py::PyErr_SetString(py::PyExc_TypeError, msg.as_ptr());
    null_mut()
}

/// `HV.cli_findex(alts, memo)` with alts a tuple of (classifier, kind, cmp).
pub unsafe extern "C" fn hv_cli_findex(hv: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms = (*hv).ms;
        let mut alts: *mut PyObject = null_mut();
        let mut memo: *mut PyObject = null_mut();
        if py::PyArg_ParseTuple(
            args,
            c"O!O!:cli_findex".as_ptr(),
            &raw mut py::PyTuple_Type,
            &mut alts as *mut _,
            &raw mut py::PyDict_Type,
            &mut memo as *mut _,
        ) == 0
        {
            return null_mut();
        }
        let numalts = py::PyTuple_GET_SIZE(alts);
        for i in 0..numalts {
            let ckc = py::PyTuple_GET_ITEM(alts, i);
            if py::PyTuple_Check(ckc) == 0 {
                return type_error(c"Tuple of TUPLES expected.");
            }
            if py::PyTuple_GET_SIZE(ckc) != 3 {
                return type_error(c"Tuple of TRIPLES expected.");
            }
            if py::PyObject_TypeCheck(py::PyTuple_GET_ITEM(ckc, 0), (*ms).ObjectClassifier_Type) == 0 {
                return type_error(c"Tuple of triples with [0] a CLASSIFIER expected.");
            }
            if py::PyUnicode_Check(py::PyTuple_GET_ITEM(ckc, 2)) == 0 {
                return type_error(c"Tuple of triples with [2] a STRING expected.");
            }
            if cli_cmp_as_int(py::PyTuple_GET_ITEM(ckc, 2)) == -1 {
                return null_mut();
            }
        }
        let s = tuplelike_new::<FindexObject>();
        if s.is_null() {
            return null_mut();
        }
        let _s = Owned(s.cast());
        (*s).alts = py::Py_NewRef(alts);
        (*s).memo = py::Py_NewRef(memo);
        (*s).kinds = py::PyTuple_New(numalts);
        (*s).cmps = py::PyTuple_New(numalts);
        if (*s).kinds.is_null() || (*s).cmps.is_null() {
            return null_mut();
        }
        for i in 0..numalts {
            let ckc = py::PyTuple_GET_ITEM(alts, i);
            let cli = py::PyTuple_GET_ITEM(ckc, 0).cast::<NyObjectClassifierObject>();
            let mk = memoized_kind(ms, cli, py::PyTuple_GET_ITEM(ckc, 1));
            if mk.is_null() {
                return null_mut();
            }
            py::PyTuple_SET_ITEM((*s).kinds, i, mk);
            let cmp = py::PyLong_FromLong(cli_cmp_as_int(py::PyTuple_GET_ITEM(ckc, 2)).into());
            if cmp.is_null() {
                return null_mut();
            }
            py::PyTuple_SET_ITEM((*s).cmps, i, cmp);
        }
        NyObjectClassifier_New(ms, s.cast(), &raw mut HV_CLI_FINDEX_DEF)
    })
}
