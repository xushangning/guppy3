//! The dict-owner classifier (from src/heapy/hv_cli_dictof.c). Building the
//! owner graph (hv_cli_dictof_update) is still in C.

use std::mem::offset_of;
use std::ptr::null_mut;

use pyo3_ffi as py;
use pyo3_ffi::PyObject;

use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::hv_cli::{classifier_def, classify, memoized_kind, CliCtor};
use crate::util::{new_ref, tuplelike_new, Owned, TupleLikeHead, TUPLELIKE_ITEMS};

#[repr(C)]
struct DictofObject {
    head: TupleLikeHead,
    hv: *mut NyHeapViewObject,
    owners: *mut NyNodeGraphObject,
    ownerclassifier: *mut NyObjectClassifierObject,
    notdictkind: *mut PyObject,
    notownedkind: *mut PyObject,
}
const _: () = assert!(offset_of!(DictofObject, hv) == TUPLELIKE_ITEMS);

/// Only exact dicts can be 'owned' (DictofDict_Check).
unsafe fn is_dict(obj: *mut PyObject) -> bool {
    py::Py_TYPE(obj) == &raw mut py::PyDict_Type
}

/// Replace the owners graph with a freshly computed one.
unsafe fn hv_cli_dictof_rebuild(self_: *mut DictofObject) -> bool {
    let new_owners = NyNodeGraph_SiblingNew((*self_).owners);
    if new_owners.is_null() {
        return false;
    }
    let _new_owners = Owned(new_owners.cast());
    hv_cli_dictof_update((*self_).hv, new_owners) != -1 && NyNodeGraph_Swap((*self_).owners, new_owners) != -1
}

unsafe extern "C" fn hv_cli_dictof_classify(
    ms: *mut HeapycState,
    self_: *mut DictofObject,
    obj: *mut PyObject,
) -> *mut PyObject {
    let s = &*self_;
    if !is_dict(obj) {
        return py::Py_NewRef(s.notdictkind);
    }
    let mut retried = false;
    loop {
        let mut lo: *mut NyNodeGraphEdge = null_mut();
        let mut hi: *mut NyNodeGraphEdge = null_mut();
        if NyNodeGraph_Region(s.owners, obj, &mut lo, &mut hi) == -1 {
            return null_mut();
        }
        if lo < hi {
            let owner = (*lo).tgt;
            if owner == py::Py_None() {
                return py::Py_NewRef(s.notownedkind);
            }
            let owner = Owned(py::Py_NewRef(owner)); // classify may run Python code
            return classify(ms, s.ownerclassifier, owner.0);
        }
        // Not in the owners graph: rebuild it once, then record the dict
        // as unowned.
        if retried {
            if NyNodeGraph_AddEdge(s.owners, obj, py::Py_None()) == -1 {
                return null_mut();
            }
            return py::Py_NewRef(s.notownedkind);
        }
        retried = true;
        if !hv_cli_dictof_rebuild(self_) {
            return null_mut();
        }
    }
}

unsafe extern "C" fn hv_cli_dictof_memoized_kind(
    ms: *mut HeapycState,
    self_: *mut DictofObject,
    obj: *mut PyObject,
) -> *mut PyObject {
    memoized_kind(ms, (*self_).ownerclassifier, obj)
}

static mut HV_CLI_DICTOF_DEF: NyObjectClassifierDef = classifier_def(
    c"cli_dictof",
    c"classifier returning ...",
    classify_fn!(hv_cli_dictof_classify, DictofObject),
    Some(classify_fn!(hv_cli_dictof_memoized_kind, DictofObject)),
    None,
);

/// `HV.cli_dictof(owners, ownerclassifier, notdictkind, notownedkind)`
#[cfg_attr(ported = "hv_cli_dictof", no_mangle)]
pub unsafe extern "C" fn hv_cli_dictof(self_: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms = (*self_).ms;
        let mut owners: *mut NyNodeGraphObject = null_mut();
        let mut ownerclassifier: *mut NyObjectClassifierObject = null_mut();
        let mut notdictkind: *mut PyObject = null_mut();
        let mut notownedkind: *mut PyObject = null_mut();
        if py::PyArg_ParseTuple(
            args,
            c"O!O!OO:cli_dictof".as_ptr(),
            (*ms).NodeGraph_Type,
            &mut owners as *mut _,
            (*ms).ObjectClassifier_Type,
            &mut ownerclassifier as *mut _,
            &mut notdictkind as *mut _,
            &mut notownedkind as *mut _,
        ) == 0
        {
            return null_mut();
        }
        let s = tuplelike_new::<DictofObject>();
        if s.is_null() {
            return null_mut();
        }
        (*s).hv = new_ref(self_);
        (*s).owners = new_ref(owners);
        (*s).ownerclassifier = new_ref(ownerclassifier);
        (*s).notdictkind = py::Py_NewRef(notdictkind);
        (*s).notownedkind = py::Py_NewRef(notownedkind);
        let r = NyObjectClassifier_New(ms, s.cast(), &raw mut HV_CLI_DICTOF_DEF);
        py::Py_DECREF(s.cast());
        r
    })
}
check_sig!(hv_cli_dictof: CliCtor);
