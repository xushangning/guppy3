//! Producer (allocation traceback) classifier (from src/heapy/hv_cli_prod.c).

use std::ffi::{c_int, CString};
use std::mem::{offset_of, size_of};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicIsize, Ordering};

use pyo3_ffi as py;
use pyo3_ffi::PyObject;

use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::hv_cli::{classifier_def, memo_setdefault, CliCtor};
use crate::util::{new_ref, tuplelike_new, Owned, TupleLikeHead, TUPLELIKE_ITEMS};

#[repr(C)]
struct ProdObject {
    head: TupleLikeHead,
    hv: *mut NyHeapViewObject,
    memo: *mut PyObject,
}
const _: () = assert!(offset_of!(ProdObject, hv) == TUPLELIKE_ITEMS);

/// sizeof(PyGC_Head) of the running interpreter; 0 until initialized. It
/// can differ from the compile-time value across minor releases
/// (python/cpython@8766cb7).
static SIZEOF_PYGC_HEAD: AtomicIsize = AtomicIsize::new(0);

const INTERNAL_MODULE: &str = "_testinternalcapi";

unsafe fn lazy_init_hv_cli_prod() -> c_int {
    if SIZEOF_PYGC_HEAD.load(Ordering::Relaxed) != 0 {
        return 0;
    }
    let compiled = size_of::<PyGC_Head>() as isize;
    if py::Py_Version == PY_VERSION_HEX as std::ffi::c_ulong {
        SIZEOF_PYGC_HEAD.store(compiled, Ordering::Relaxed);
        return 0;
    }
    let attr = PyImport_ImportModuleAttrString(c"_testinternalcapi".as_ptr(), c"SIZEOF_PYGC_HEAD".as_ptr());
    if !attr.is_null() {
        let _attr = Owned(attr);
        let n = py::PyLong_AsSsize_t(attr);
        if n >= 0 {
            SIZEOF_PYGC_HEAD.store(n, Ordering::Relaxed);
            return 0;
        }
    }
    // Fall back to the compile-time size for ordinary exceptions.
    if py::PyErr_ExceptionMatches(py::PyExc_Exception) == 0 || py::PyErr_ExceptionMatches(py::PyExc_MemoryError) != 0 {
        return -1;
    }
    py::PyErr_Clear();
    SIZEOF_PYGC_HEAD.store(compiled, Ordering::Relaxed);
    let msg = CString::new(format!(
        "Unable to determine sizeof(PyGC_Head) from {INTERNAL_MODULE}.SIZEOF_PYGC_HEAD, assuming {compiled}"
    ))
    .unwrap();
    if py::PyErr_WarnEx(py::PyExc_UserWarning, msg.as_ptr(), 1) == -1 {
        return -1;
    }
    0
}

unsafe extern "C" fn hv_cli_prod_memoized_kind(ms: *mut HeapycState, self_: *mut ProdObject, kind: *mut PyObject) -> *mut PyObject {
    memo_setdefault(ms, (*self_).memo, kind)
}

/// The first frame of the tracemalloc traceback of obj's allocation, or None.
unsafe extern "C" fn hv_cli_prod_classify(ms: *mut HeapycState, self_: *mut ProdObject, obj: *mut PyObject) -> *mut PyObject {
    // Address of the allocation; see _tracemalloc.c:_tracemalloc__get_object_traceback.
    let type_ = py::Py_TYPE(obj);
    let is_gc = py::PyType_IS_GC(type_) != 0;
    let mut ptr = obj as usize;
    if is_gc {
        ptr -= SIZEOF_PYGC_HEAD.load(Ordering::Relaxed) as usize;
    }
    // https://github.com/python/cpython/issues/101430. _PyType_PreHeaderSize
    // includes the compile-time sizeof(PyGC_Head), already accounted for.
    ptr -= _PyType_PreHeaderSize(type_.cast());
    if is_gc {
        ptr += size_of::<PyGC_Head>();
    }
    let tb = _PyTraceMalloc_GetTraceback(0, ptr);
    if tb.is_null() {
        return null_mut();
    }
    let _tb = Owned(tb);
    let kind = if py::PySequence_Check(tb) != 0 && py::PySequence_Length(tb) > 0 {
        py::PySequence_GetItem(tb, 0)
    } else if py::PyErr_Occurred().is_null() {
        py::Py_NewRef(py::Py_None())
    } else {
        null_mut()
    };
    if kind.is_null() {
        return null_mut();
    }
    let _kind = Owned(kind);
    hv_cli_prod_memoized_kind(ms, self_, kind)
}

/// a <= b for (filename, lineno) kinds: filename starts with b's and
/// lineno <= b's; None elements match anything.
unsafe extern "C" fn hv_cli_prod_le(_self: *mut PyObject, a: *mut PyObject, b: *mut PyObject) -> c_int {
    let none = py::Py_None();
    if a == none || b == none {
        return (a == none && b == none) as c_int;
    }
    if py::PyTuple_Check(a) == 0 || py::PyTuple_Check(b) == 0 {
        return 0;
    }
    for i in 0..2 {
        let (ae, be) = (py::PyTuple_GetItem(a, i), py::PyTuple_GetItem(b, i));
        if ae.is_null() || be.is_null() {
            return -1;
        }
        if ae == none || be == none {
            continue;
        }
        let k = py::PyObject_RichCompareBool(ae, be, py::Py_EQ);
        if k < 0 {
            return k;
        }
        if k != 0 {
            continue;
        }
        let k = if i == 0 {
            // filename: a.startswith(b)
            if py::PySequence_Check(ae) == 0 || py::PySequence_Check(be) == 0 {
                return 0;
            }
            let len = py::PySequence_Length(be);
            if len < 0 {
                return len as c_int;
            }
            let substr = py::PySequence_GetSlice(ae, 0, len);
            if substr.is_null() {
                return -1;
            }
            let _substr = Owned(substr);
            py::PyObject_RichCompareBool(substr, be, py::Py_EQ)
        } else {
            // lineno
            py::PyObject_RichCompareBool(ae, be, py::Py_LE)
        };
        if k <= 0 {
            return k;
        }
    }
    1
}

static mut HV_CLI_PROD_DEF: NyObjectClassifierDef = classifier_def(
    c"hv_cli_prod",
    c"classifier returning object producer",
    classify_fn!(hv_cli_prod_classify, ProdObject),
    Some(classify_fn!(hv_cli_prod_memoized_kind, ProdObject)),
    Some(hv_cli_prod_le),
);

/// `HV.cli_prod(memo)`: classifies by the allocating source line.
#[cfg_attr(ported = "hv_cli_prod", no_mangle)]
pub unsafe extern "C" fn hv_cli_prod(self_: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mut memo: *mut PyObject = null_mut();
        if py::PyArg_ParseTuple(args, c"O!:cli_prod".as_ptr(), &raw mut py::PyDict_Type, &mut memo as *mut _) == 0 {
            return null_mut();
        }
        if lazy_init_hv_cli_prod() < 0 {
            return null_mut();
        }
        let s = tuplelike_new::<ProdObject>();
        if s.is_null() {
            return null_mut();
        }
        (*s).hv = new_ref(self_);
        (*s).memo = py::Py_NewRef(memo);
        let r = NyObjectClassifier_New((*self_).ms, s.cast(), &raw mut HV_CLI_PROD_DEF);
        py::Py_DECREF(s.cast());
        r
    })
}
check_sig!(hv_cli_prod: CliCtor);
