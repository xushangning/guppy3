//! Referrer-classification-set classifier (from src/heapy/hv_cli_rcs.c).

use std::ffi::c_int;
use std::mem::offset_of;
use std::ptr::null_mut;

use pyo3::ffi as py;
use pyo3::ffi::PyObject;

use crate::ffi::*;
#[allow(unused_imports)]
use crate::sets::NyNodeSet_be_immutable;
#[allow(unused_imports)]
use crate::sets::NyNodeSet_iterate;
#[allow(unused_imports)]
use crate::sets::NyNodeSet_setobj;
#[allow(unused_imports)]
use crate::classifier::NyObjectClassifier_New;
#[allow(unused_imports)]
use crate::xt::hv_mutnodeset_new;
#[allow(unused_imports)]
use crate::iterate::iterable_iterate;
#[allow(unused_imports)]
use crate::iterate::iterable_materialize;
use crate::guard::ffi_guard;
use crate::hv_cli::{classifier_def, classify, memo_setdefault};
use crate::util::{new_ref, tuplelike_new, Owned, TupleLikeHead, TUPLELIKE_ITEMS};

#[repr(C)]
struct RetclasetObject {
    head: TupleLikeHead,
    hv: *mut NyHeapViewObject,
    cli: *mut NyObjectClassifierObject,
    rg: *mut NyNodeGraphObject,
    memo: *mut PyObject,
}
const _: () = assert!(offset_of!(RetclasetObject, hv) == TUPLELIKE_ITEMS);

/// Make `*ns` immutable (it may be replaced) and memoize it. Consumes `*ns`.
unsafe fn freeze_and_memoize(ms: *mut HeapycState, self_: *mut RetclasetObject, mut ns: *mut NyNodeSetObject) -> *mut PyObject {
    let r = if NyNodeSet_be_immutable(&mut ns) == -1 {
        null_mut()
    } else {
        memo_setdefault(ms, (*self_).memo, ns.cast())
    };
    py::Py_XDECREF(ns.cast());
    r
}

#[repr(C)]
struct MemoRcsArg {
    ms: *mut HeapycState,
    cli: *mut NyObjectClassifierObject,
    ns: *mut NyNodeSetObject,
}

unsafe extern "C" fn rcs_visit_memoize_sub(obj: *mut PyObject, arg: *mut MemoRcsArg) -> c_int {
    let arg = &*arg;
    let mk = (*(*arg.cli).def).memoized_kind.expect("checked by caller");
    let obj = mk(arg.ms, (*arg.cli).self_, obj);
    if obj.is_null() {
        return -1;
    }
    let _obj = Owned(obj);
    if NyNodeSet_setobj(arg.ns, obj) == -1 {
        -1
    } else {
        0
    }
}

unsafe extern "C" fn hv_cli_rcs_memoized_kind(ms: *mut HeapycState, self_: *mut RetclasetObject, kind: *mut PyObject) -> *mut PyObject {
    if py::PyObject_TypeCheck(kind, (*(*ms).nodeset_exports).nodeset_type) == 0 {
        py::PyErr_SetString(
            py::PyExc_TypeError,
            c"hv_cli_rcs_memoized_kind: nodeset object (immutable) expected.".as_ptr(),
        );
        return null_mut();
    }
    if (*(*(*self_).cli).def).memoized_kind.is_none() {
        return memo_setdefault(ms, (*self_).memo, kind);
    }
    let mat = iterable_materialize(ms, kind);
    if mat.is_null() {
        return null_mut();
    }
    let _mat = Owned(mat);
    let mut arg = MemoRcsArg { ms, cli: (*self_).cli, ns: hv_mutnodeset_new((*self_).hv) };
    if arg.ns.is_null() {
        return null_mut();
    }
    if iterable_iterate(ms, mat, as_visitproc!(rcs_visit_memoize_sub, MemoRcsArg), (&raw mut arg).cast()) == -1 {
        py::Py_DECREF(arg.ns.cast());
        return null_mut();
    }
    freeze_and_memoize(ms, self_, arg.ns)
}

#[repr(C)]
struct RCSTravArg {
    self_: *mut RetclasetObject,
    ms: *mut HeapycState,
    ri: *mut NyNodeSetObject,
}

unsafe extern "C" fn hv_cli_rcs_rec(obj: *mut PyObject, ta: *mut RCSTravArg) -> c_int {
    let ta = &*ta;
    let kind = classify(ta.ms, (*ta.self_).cli, obj);
    if kind.is_null() {
        return -1;
    }
    let _kind = Owned(kind);
    if NyNodeSet_setobj(ta.ri, kind) == -1 {
        -1
    } else {
        0
    }
}

/// The set of classifications of obj's referrers (from the referrer graph).
unsafe extern "C" fn hv_cli_rcs_classify(ms: *mut HeapycState, self_: *mut RetclasetObject, obj: *mut PyObject) -> *mut PyObject {
    let s = &*self_;
    let mut ta = RCSTravArg { self_, ms, ri: hv_mutnodeset_new(s.hv) };
    let referrers = hv_mutnodeset_new(s.hv);
    let _referrers = Owned(referrers.cast());
    if ta.ri.is_null() || referrers.is_null() {
        py::Py_XDECREF(ta.ri.cast());
        return null_mut();
    }
    let ok = (|| {
        let Some(edges) = crate::nodegraph::region(s.rg, obj) else { return false };
        for e in edges {
            if e.tgt != py::Py_None() && NyNodeSet_setobj(referrers, e.tgt) == -1 {
                return false;
            }
        }
        NyNodeSet_iterate(referrers, as_visitproc!(hv_cli_rcs_rec, RCSTravArg), (&raw mut ta).cast()) != -1
    })();
    if !ok {
        py::Py_DECREF(ta.ri.cast());
        return null_mut();
    }
    freeze_and_memoize(ms, self_, ta.ri)
}

unsafe extern "C" fn hv_cli_rcs_le(_self: *mut PyObject, a: *mut PyObject, b: *mut PyObject) -> c_int {
    py::PyObject_RichCompareBool(a, b, py::Py_LE)
}

static mut HV_CLI_RCS_DEF: NyObjectClassifierDef = classifier_def(
    c"hv_cli_rcs",
    c"classifier returning ...",
    classify_fn!(hv_cli_rcs_classify, RetclasetObject),
    Some(classify_fn!(hv_cli_rcs_memoized_kind, RetclasetObject)),
    Some(hv_cli_rcs_le),
);

/// `HV.cli_rcs(referrers, classifier, memo)`
pub unsafe extern "C" fn hv_cli_rcs(hv: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms = (*hv).ms;
        let mut rg: *mut NyNodeGraphObject = null_mut();
        let mut cli: *mut NyObjectClassifierObject = null_mut();
        let mut memo: *mut PyObject = null_mut();
        if py::PyArg_ParseTuple(
            args,
            c"O!O!O!:cli_rcs".as_ptr(),
            (*ms).NodeGraph_Type,
            &mut rg as *mut _,
            (*ms).ObjectClassifier_Type,
            &mut cli as *mut _,
            &raw mut py::PyDict_Type,
            &mut memo as *mut _,
        ) == 0
        {
            return null_mut();
        }
        let s = tuplelike_new::<RetclasetObject>();
        if s.is_null() {
            return null_mut();
        }
        (*s).hv = new_ref(hv);
        (*s).rg = new_ref(rg);
        (*s).cli = new_ref(cli);
        (*s).memo = py::Py_NewRef(memo);
        let r = NyObjectClassifier_New(ms, s.cast(), &raw mut HV_CLI_RCS_DEF);
        py::Py_DECREF(s.cast());
        r
    })
}
