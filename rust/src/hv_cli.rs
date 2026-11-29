//! Simple classifiers (from src/heapy/hv_cli.c, hv_cli_id.c,
//! hv_cli_indisize.c) and the helpers every classifier port uses.

use std::ffi::{c_char, c_int, CStr};
use std::mem::{offset_of, size_of};
use std::ptr::null_mut;

use pyo3_ffi as py;
use pyo3_ffi::PyObject;

use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::util::{new_ref, none, tuplelike_new, TupleLikeHead, TUPLELIKE_ITEMS};

/// `classify` / `memoized_kind` slot of NyObjectClassifierDef.
pub type Classify = unsafe extern "C" fn(*mut HeapycState, *mut PyObject, *mut PyObject) -> *mut PyObject;
/// `cmp_le` slot of NyObjectClassifierDef.
pub type CmpLe = unsafe extern "C" fn(*mut PyObject, *mut PyObject, *mut PyObject) -> c_int;
/// Signature shared by the `HV.cli_*` constructors.
pub type CliCtor = unsafe extern "C" fn(*mut NyHeapViewObject, *mut PyObject) -> *mut PyObject;

/// Cast a classify/memoized_kind function whose `self` is a concrete
/// classifier-data type to the generic slot type.
macro_rules! classify_fn {
    ($f:expr, $self_ty:ty) => {
        unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(*mut HeapycState, *mut $self_ty, *mut PyObject) -> *mut PyObject,
                crate::hv_cli::Classify,
            >($f)
        }
    };
}

/// A classifier definition (NyObjectClassifierDef) as a constant.
pub const fn classifier_def(
    name: &'static CStr,
    doc: &'static CStr,
    classify: Classify,
    memoized_kind: Option<Classify>,
    cmp_le: Option<CmpLe>,
) -> NyObjectClassifierDef {
    NyObjectClassifierDef {
        flags: 0,
        size: size_of::<NyObjectClassifierDef>() as c_int,
        name: name.as_ptr() as *mut c_char,
        doc: doc.as_ptr() as *mut c_char,
        classify: Some(classify),
        memoized_kind,
        cmp_le,
    }
}

/// Call a classifier's `classify`.
pub unsafe fn classify(ms: *mut HeapycState, cli: *mut NyObjectClassifierObject, obj: *mut PyObject) -> *mut PyObject {
    let f = (*(*cli).def).classify.expect("classifier without classify");
    f(ms, (*cli).self_, obj)
}

/// Apply a classifier's `memoized_kind` if it has one; always returns a new
/// reference (or NULL on error).
pub unsafe fn memoized_kind(ms: *mut HeapycState, cli: *mut NyObjectClassifierObject, kind: *mut PyObject) -> *mut PyObject {
    match (*(*cli).def).memoized_kind {
        Some(f) => f(ms, (*cli).self_, kind),
        None => py::Py_NewRef(kind),
    }
}

/// Memoize `kind` in the `memo` dict: return the value already stored for an
/// equal key, else store `kind` itself. New reference.
pub unsafe fn memo_setdefault(ms: *mut HeapycState, memo: *mut PyObject, kind: *mut PyObject) -> *mut PyObject {
    NY_ASSERT_IMMUTABLE_BUILTIN(ms, kind);
    let mut result: *mut PyObject = null_mut();
    if PyDict_SetDefaultRef(memo, kind, kind, &mut result) == -1 {
        return null_mut();
    }
    result
}

// ---- cli_none -----------------------------------------------------------

unsafe extern "C" fn hv_cli_none_classify(_ms: *mut HeapycState, _self: *mut PyObject, _arg: *mut PyObject) -> *mut PyObject {
    none()
}

unsafe extern "C" fn hv_cli_none_le(_self: *mut PyObject, _a: *mut PyObject, _b: *mut PyObject) -> c_int {
    1
}

static mut HV_CLI_NONE_DEF: NyObjectClassifierDef =
    classifier_def(c"cli_none", c"classifier returning None", hv_cli_none_classify, None, Some(hv_cli_none_le));

/// `HV.cli_none()`: classifies every object as None.
#[cfg_attr(ported = "hv_cli_none", no_mangle)]
pub unsafe extern "C" fn hv_cli_none(self_: *mut NyHeapViewObject, _args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe { NyObjectClassifier_New((*self_).ms, self_.cast(), &raw mut HV_CLI_NONE_DEF) })
}
check_sig!(hv_cli_none: CliCtor);

// ---- cli_type -----------------------------------------------------------

unsafe extern "C" fn hv_cli_type_classify(_ms: *mut HeapycState, _hv: *mut PyObject, obj: *mut PyObject) -> *mut PyObject {
    py::Py_NewRef(py::Py_TYPE(obj).cast())
}

unsafe extern "C" fn hv_cli_type_le(_self: *mut PyObject, a: *mut PyObject, b: *mut PyObject) -> c_int {
    if py::PyType_Check(a) == 0 || py::PyType_Check(b) == 0 {
        py::PyErr_SetString(py::PyExc_TypeError, c"hv_cli_type_le: types expected".as_ptr());
        return -1;
    }
    (a == b || py::PyType_IsSubtype(a.cast(), b.cast()) != 0) as c_int
}

static mut HV_CLI_TYPE_DEF: NyObjectClassifierDef = classifier_def(
    c"cli_type",
    c"classifier returning object type",
    hv_cli_type_classify,
    None,
    Some(hv_cli_type_le),
);

/// `HV.cli_type()`: classifies by type.
#[cfg_attr(ported = "hv_cli_type", no_mangle)]
pub unsafe extern "C" fn hv_cli_type(self_: *mut NyHeapViewObject, _args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe { NyObjectClassifier_New((*self_).ms, self_.cast(), &raw mut HV_CLI_TYPE_DEF) })
}
check_sig!(hv_cli_type: CliCtor);

// ---- cli_id -------------------------------------------------------------

unsafe extern "C" fn hv_cli_id_classify(_ms: *mut HeapycState, _self: *mut PyObject, arg: *mut PyObject) -> *mut PyObject {
    py::Py_NewRef(arg)
}

unsafe extern "C" fn hv_cli_id_le(_self: *mut PyObject, a: *mut PyObject, b: *mut PyObject) -> c_int {
    (a <= b) as c_int
}

static mut HV_CLI_ID_DEF: NyObjectClassifierDef = classifier_def(
    c"cli_id",
    c"classifier returning the object itself",
    hv_cli_id_classify,
    None,
    Some(hv_cli_id_le),
);

/// `HV.cli_id()`: classifies by identity.
#[cfg_attr(ported = "hv_cli_id", no_mangle)]
pub unsafe extern "C" fn hv_cli_id(self_: *mut NyHeapViewObject, _args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe { NyObjectClassifier_New((*self_).ms, self_.cast(), &raw mut HV_CLI_ID_DEF) })
}
check_sig!(hv_cli_id: CliCtor);

// ---- cli_indisize -------------------------------------------------------

#[repr(C)]
struct IndisizeObject {
    head: TupleLikeHead,
    hv: *mut NyHeapViewObject,
    memo: *mut PyObject,
}
const _: () = assert!(offset_of!(IndisizeObject, hv) == TUPLELIKE_ITEMS);

unsafe extern "C" fn hv_cli_indisize_memoized_kind(
    ms: *mut HeapycState,
    self_: *mut IndisizeObject,
    size: *mut PyObject,
) -> *mut PyObject {
    // Caller assumes it owns both size and the return value.
    memo_setdefault(ms, (*self_).memo, size)
}

unsafe extern "C" fn hv_cli_indisize_classify(
    ms: *mut HeapycState,
    self_: *mut IndisizeObject,
    obj: *mut PyObject,
) -> *mut PyObject {
    let raw_size = hv_std_size((*self_).hv, obj);
    if raw_size == usize::MAX {
        return null_mut();
    }
    let size = py::PyLong_FromSsize_t(raw_size as isize);
    if size.is_null() {
        return null_mut();
    }
    let memoed = hv_cli_indisize_memoized_kind(ms, self_, size);
    py::Py_DECREF(size);
    memoed
}

unsafe extern "C" fn hv_cli_indisize_le(_self: *mut PyObject, a: *mut PyObject, b: *mut PyObject) -> c_int {
    py::PyObject_RichCompareBool(a, b, py::Py_LE)
}

static mut HV_CLI_INDISIZE_DEF: NyObjectClassifierDef = classifier_def(
    c"cli_type", // sic: the C version names it cli_type too
    c"classifier returning object size",
    classify_fn!(hv_cli_indisize_classify, IndisizeObject),
    Some(classify_fn!(hv_cli_indisize_memoized_kind, IndisizeObject)),
    Some(hv_cli_indisize_le),
);

/// `HV.cli_indisize(memo)`: classifies by individual size.
#[cfg_attr(ported = "hv_cli_indisize", no_mangle)]
pub unsafe extern "C" fn hv_cli_indisize(self_: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mut memo: *mut PyObject = null_mut();
        if py::PyArg_ParseTuple(args, c"O!:cli_indisize".as_ptr(), &raw mut py::PyDict_Type, &mut memo as *mut _) == 0 {
            return null_mut();
        }
        let s = tuplelike_new::<IndisizeObject>();
        if s.is_null() {
            return null_mut();
        }
        (*s).hv = new_ref(self_);
        (*s).memo = py::Py_NewRef(memo);
        let r = NyObjectClassifier_New((*self_).ms, s.cast(), &raw mut HV_CLI_INDISIZE_DEF);
        py::Py_DECREF(s.cast());
        r
    })
}
check_sig!(hv_cli_indisize: CliCtor);

// ---- cli_idset ----------------------------------------------------------

unsafe extern "C" fn hv_cli_idset_classify(ms: *mut HeapycState, hv: *mut NyHeapViewObject, arg: *mut PyObject) -> *mut PyObject {
    NyImmNodeSet_NewSingleton((*(*ms).nodeset_exports).ms, arg, (*hv)._hiding_tag_).cast()
}

unsafe extern "C" fn hv_cli_idset_le(_self: *mut PyObject, a: *mut PyObject, b: *mut PyObject) -> c_int {
    py::PyObject_RichCompareBool(a, b, py::Py_LE)
}

static mut HV_CLI_IDSET_DEF: NyObjectClassifierDef = classifier_def(
    c"cli_idset",
    c"classifier returning singleton set containing object itself",
    classify_fn!(hv_cli_idset_classify, NyHeapViewObject),
    None,
    Some(hv_cli_idset_le),
);

/// `HV.cli_idset()`: classifies by a singleton set of the object.
#[cfg_attr(ported = "hv_cli_idset", no_mangle)]
pub unsafe extern "C" fn hv_cli_idset(self_: *mut NyHeapViewObject, _args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe { NyObjectClassifier_New((*self_).ms, self_.cast(), &raw mut HV_CLI_IDSET_DEF) })
}
check_sig!(hv_cli_idset: CliCtor);
