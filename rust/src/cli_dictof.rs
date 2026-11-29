//! The dict-owner classifier (from src/heapy/hv_cli_dictof.c). Building the
//! owner graph (hv_cli_dictof_update) is still in C.

use std::mem::offset_of;
use std::ptr::null_mut;

use pyo3::ffi as py;
use pyo3::ffi::PyObject;

use crate::ffi::*;
#[allow(unused_imports)]
use crate::sets::NyMutNodeSet_New;
#[allow(unused_imports)]
use crate::sets::NyNodeSet_setobj;
#[allow(unused_imports)]
use crate::nodegraph::NyNodeGraph_AddEdge;
#[allow(unused_imports)]
use crate::nodegraph::NyNodeGraph_Region;
#[allow(unused_imports)]
use crate::nodegraph::NyNodeGraph_SiblingNew;
#[allow(unused_imports)]
use crate::nodegraph::NyNodeGraph_Swap;
#[allow(unused_imports)]
use crate::classifier::NyObjectClassifier_New;
#[allow(unused_imports)]
use crate::iterate::gc_get_objects;
#[allow(unused_imports)]
use crate::hv::hv_heap;
use crate::guard::ffi_guard;
use crate::hv_cli::{classifier_def, classify, memoized_kind};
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

// ---- building the owner graph ------------------------------------------------

use crate::stw::StopWorld;

/// hv.static_types as a list, computing it (via a heap walk) if empty.
unsafe fn static_types_list(hv: *mut NyHeapViewObject) -> *mut PyObject {
    let len = py::PyObject_Length((*hv).static_types);
    if len == -1 {
        return null_mut();
    }
    if len == 0 {
        let h = hv_heap(hv, py::Py_None()); // fills static_types
        if h.is_null() {
            return null_mut();
        }
        py::Py_DECREF(h);
    }
    py::PySequence_List((*hv).static_types)
}

#[repr(C)]
struct DictofTravArg {
    hv: *mut NyHeapViewObject,
    dictsowned: *mut NyNodeSetObject,
    rg: *mut NyNodeGraphObject,
}

/// Record a dict that nothing has claimed as unowned (edge to None).
unsafe fn note_unowned(ta: &DictofTravArg, obj: *mut PyObject) -> std::ffi::c_int {
    match NyNodeSet_setobj(ta.dictsowned, obj) {
        -1 => -1,
        0 => {
            if NyNodeGraph_AddEdge(ta.rg, obj, py::Py_None()) == -1 {
                -1
            } else {
                0
            }
        }
        _ => 0,
    }
}

unsafe extern "C" fn hv_cli_dictof_update_rec(obj: *mut PyObject, ta: *mut DictofTravArg) -> std::ffi::c_int {
    if is_dict(obj) {
        note_unowned(&*ta, obj)
    } else {
        0
    }
}

/// Fill rg with an edge from every dict to its owner: first the __dict__ of
/// every object (static types and gc objects), then None for dicts reached
/// otherwise.
pub unsafe extern "C" fn hv_cli_dictof_update(hv: *mut NyHeapViewObject, rg: *mut NyNodeGraphObject) -> std::ffi::c_int {
    ffi_guard(|| unsafe {
        let ms = (*hv).ms;
        let mut ta = DictofTravArg { hv, dictsowned: NyMutNodeSet_New((*(*ms).nodeset_exports).ms), rg };
        if ta.dictsowned.is_null() {
            return -1;
        }
        let _owned = Owned(ta.dictsowned.cast());
        let static_types = Owned(static_types_list(hv));
        if static_types.0.is_null() {
            return -1;
        }
        let objects = Owned(gc_get_objects(ms));
        if objects.0.is_null() {
            return -1;
        }
        let lists = [static_types.0, objects.0];
        let _world = StopWorld::new();
        for &list in &lists {
            let len = py::PyList_Size(list);
            if len == -1 {
                return -1;
            }
            for i in 0..len {
                let obj = py::PyList_GET_ITEM(list, i);
                let dp = _PyObject_GetDictPtr(obj);
                if !dp.is_null() && !(*dp).is_null() {
                    if NyNodeGraph_AddEdge(ta.rg, *dp, obj) == -1 || NyNodeSet_setobj(ta.dictsowned, *dp) == -1 {
                        return -1;
                    }
                }
            }
        }
        for &list in &lists {
            for i in 0..py::PyList_Size(list) {
                let obj = py::PyList_GET_ITEM(list, i);
                if obj == ta.dictsowned.cast() {
                    continue;
                }
                if is_dict(obj) && note_unowned(&ta, obj) == -1 {
                    return -1;
                }
                if py::PyObject_IS_GC(obj) != 0 {
                    let trav = (*py::Py_TYPE(obj)).tp_traverse.expect("GC type without tp_traverse");
                    let visit = crate::util::visitproc_of(as_visitproc!(hv_cli_dictof_update_rec, DictofTravArg));
                    if trav(obj, visit, (&raw mut ta).cast()) == -1 {
                        return -1;
                    }
                }
            }
        }
        0
    })
}
