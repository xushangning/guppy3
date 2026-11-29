//! The AND classifier and NodeTuple, its kind type (from src/heapy/hv_cli_and.c).
//! NodeTuple's type object (spec, slots, traverse) is still defined in C.

use std::ffi::c_int;
use std::mem::offset_of;
use std::ptr::null_mut;

use pyo3_ffi as py;
use pyo3_ffi::{PyObject, Py_hash_t};

use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::hv_cli::{classifier_def, classify, memo_setdefault, memoized_kind, CliCtor};
use crate::util::{py_bool, tuplelike_new, TupleLikeHead, TUPLELIKE_ITEMS};

#[repr(C)]
struct CliAndObject {
    head: TupleLikeHead,
    classifiers: *mut PyObject,
    memo: *mut PyObject,
}
const _: () = assert!(offset_of!(CliAndObject, classifiers) == TUPLELIKE_ITEMS);

/// A NodeTuple of `size` NULL items (the caller fills them).
unsafe fn nodetuple_new(ms: *mut HeapycState, size: isize) -> *mut PyObject {
    let op = py::_PyObject_GC_NewVar((*ms).NodeTuple_Type, size).cast::<PyTupleObject>();
    if op.is_null() {
        return null_mut();
    }
    (*op).ob_item.as_mut_ptr().write_bytes(0, size as usize);
    py::PyObject_GC_Track(op.cast());
    op.cast()
}

unsafe fn items<'a>(t: *mut PyObject) -> &'a [*mut PyObject] {
    let t = t.cast::<PyTupleObject>();
    std::slice::from_raw_parts((*t).ob_item.as_ptr(), py::Py_SIZE(t.cast()) as usize)
}

unsafe extern "C" fn hv_cli_and_memoized_kind(
    ms: *mut HeapycState,
    self_: *mut CliAndObject,
    kind: *mut PyObject,
) -> *mut PyObject {
    if py::PyTuple_Check(kind) == 0 {
        py::PyErr_SetString(
            py::PyExc_TypeError,
            c"cli_and_memoized_kind: argument must be a (subtype of) tuple.".as_ptr(),
        );
        return null_mut();
    }
    let size = py::PyTuple_GET_SIZE(kind);
    if size != py::PyTuple_GET_SIZE((*self_).classifiers) {
        py::PyErr_SetString(py::PyExc_ValueError, c"cli_and_memoized_kind: wrong length of argument.".as_ptr());
        return null_mut();
    }
    let nt = nodetuple_new(ms, size);
    if nt.is_null() {
        return null_mut();
    }
    for i in 0..size {
        let cli = py::PyTuple_GET_ITEM((*self_).classifiers, i).cast::<NyObjectClassifierObject>();
        let superkind = memoized_kind(ms, cli, py::PyTuple_GET_ITEM(kind, i));
        if superkind.is_null() {
            py::Py_DECREF(nt);
            return null_mut();
        }
        py::PyTuple_SET_ITEM(nt, i, superkind);
    }
    let result = memo_setdefault(ms, (*self_).memo, nt);
    py::Py_DECREF(nt);
    result
}

unsafe extern "C" fn hv_cli_and_classify(
    ms: *mut HeapycState,
    self_: *mut CliAndObject,
    obj: *mut PyObject,
) -> *mut PyObject {
    let classifiers = (*self_).classifiers;
    let n = py::PyTuple_GET_SIZE(classifiers);
    let kind = nodetuple_new(ms, n);
    if kind.is_null() {
        return null_mut();
    }
    for i in 0..n {
        let cli = py::PyTuple_GET_ITEM(classifiers, i).cast::<NyObjectClassifierObject>();
        let superkind = classify(ms, cli, obj);
        if superkind.is_null() {
            py::Py_DECREF(kind);
            return null_mut();
        }
        py::PyTuple_SET_ITEM(kind, i, superkind);
    }
    let result = memo_setdefault(ms, (*self_).memo, kind);
    py::Py_DECREF(kind);
    result
}

static mut HV_CLI_AND_DEF: NyObjectClassifierDef = classifier_def(
    c"cli_and",
    c"classifier based on a combination  of other subclassifiers",
    classify_fn!(hv_cli_and_classify, CliAndObject),
    Some(classify_fn!(hv_cli_and_memoized_kind, CliAndObject)),
    None,
);

/// `HV.cli_and(classifiers, memo)`: kind is the tuple of the kinds given by
/// each classifier.
#[cfg_attr(ported = "hv_cli_and", no_mangle)]
pub unsafe extern "C" fn hv_cli_and(hv: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mut classifiers: *mut PyObject = null_mut();
        let mut memo: *mut PyObject = null_mut();
        if py::PyArg_ParseTuple(
            args,
            c"O!O!:cli_and".as_ptr(),
            &raw mut py::PyTuple_Type,
            &mut classifiers as *mut _,
            &raw mut py::PyDict_Type,
            &mut memo as *mut _,
        ) == 0
        {
            return null_mut();
        }
        for &c in items(classifiers) {
            if py::PyObject_TypeCheck(c, (*(*hv).ms).ObjectClassifier_Type) == 0 {
                py::PyErr_SetString(
                    py::PyExc_TypeError,
                    c"cli_and: classifiers argument must contain classifier objects.".as_ptr(),
                );
                return null_mut();
            }
        }
        let s = tuplelike_new::<CliAndObject>();
        if s.is_null() {
            return null_mut();
        }
        (*s).classifiers = py::Py_NewRef(classifiers);
        (*s).memo = py::Py_NewRef(memo);
        let r = NyObjectClassifier_New((*hv).ms, s.cast(), &raw mut HV_CLI_AND_DEF);
        py::Py_DECREF(s.cast());
        r
    })
}
check_sig!(hv_cli_and: CliCtor);

/// tp_hash of NodeTuple: combines the item addresses.
#[cfg_attr(ported = "nodetuple_hash", no_mangle)]
pub unsafe extern "C" fn nodetuple_hash(v: *mut PyTupleObject) -> Py_hash_t {
    let items = items(v.cast());
    let mut x: Py_hash_t = 0x436587;
    for &p in items {
        x = 1000003_isize.wrapping_mul(x) ^ (p as Py_hash_t);
    }
    x ^= items.len() as Py_hash_t;
    if x == -1 {
        -2
    } else {
        x
    }
}
check_sig!(nodetuple_hash: unsafe extern "C" fn(*mut PyTupleObject) -> Py_hash_t);

/// tp_richcompare of NodeTuple: lexicographic on item addresses, then length.
#[cfg_attr(ported = "nodetuple_richcompare", no_mangle)]
pub unsafe extern "C" fn nodetuple_richcompare(v: *mut PyObject, w: *mut PyObject, op: c_int) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms: *mut HeapycState = NyType_AssertModuleState(py::Py_TYPE(v), &raw mut heapyc_def).cast();
        if py::PyObject_TypeCheck(v, (*ms).NodeTuple_Type) == 0 || py::PyObject_TypeCheck(w, (*ms).NodeTuple_Type) == 0 {
            return py::Py_NewRef(py::Py_NotImplemented());
        }
        let (vt, wt) = (items(v), items(w));
        if vt.len() != wt.len() {
            // The common case, for dict lookup which is the intended use.
            if op == py::Py_EQ {
                return py_bool(false);
            } else if op == py::Py_NE {
                return py_bool(true);
            }
        }
        // First index where the items differ; else compare the lengths.
        let (vi, wi) = match vt.iter().zip(wt).find(|(a, b)| a != b) {
            Some((&a, &b)) => (a as isize, b as isize),
            None => (vt.len() as isize, wt.len() as isize),
        };
        let cmp = match op {
            py::Py_LT => vi < wi,
            py::Py_LE => vi <= wi,
            py::Py_EQ => vi == wi,
            py::Py_NE => vi != wi,
            py::Py_GT => vi > wi,
            py::Py_GE => vi >= wi,
            _ => return null_mut(), // cannot happen
        };
        py_bool(cmp)
    })
}
check_sig!(nodetuple_richcompare: unsafe extern "C" fn(*mut PyObject, *mut PyObject, c_int) -> *mut PyObject);

/// tp_traverse of NodeTuple: its type, then the tuple items.
#[cfg_attr(ported = "nodetuple_traverse", no_mangle)]
pub unsafe extern "C" fn nodetuple_traverse(o: *mut PyObject, visit: Option<unsafe extern "C" fn(*mut PyObject, *mut std::ffi::c_void) -> c_int>, arg: *mut std::ffi::c_void) -> c_int {
    visit!(visit, arg, py::Py_TYPE(o));
    let trav = py::PyTuple_Type.tp_traverse.expect("tuple without tp_traverse");
    trav(o, crate::util::visitproc_of(visit), arg)
}
check_sig!(nodetuple_traverse: unsafe extern "C" fn(*mut PyObject, Option<unsafe extern "C" fn(*mut PyObject, *mut std::ffi::c_void) -> c_int>, *mut std::ffi::c_void) -> c_int);
