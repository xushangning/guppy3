//! ObjectClassifier methods (from src/heapy/classifier.c). The type itself
//! is still defined in C.

use std::ffi::c_int;
use std::ptr::null_mut;

use pyo3_ffi as py;
use pyo3_ffi::PyObject;

use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::hv_cli::{classify, memoized_kind};
use crate::ffi::PyDict_SetDefaultRef;
use crate::util::Owned;

type Method = unsafe extern "C" fn(*mut NyObjectClassifierObject, *mut PyObject) -> *mut PyObject;

unsafe fn module_state(cli: *mut NyObjectClassifierObject) -> *mut HeapycState {
    NyType_AssertModuleState(py::Py_TYPE(cli.cast()), &raw mut heapyc_def).cast()
}

#[repr(C)]
struct SelectArg {
    cli: *mut NyObjectClassifierObject,
    ms: *mut HeapycState,
    kind: *mut PyObject,
    ret: *mut PyObject,
    cmp: c_int,
}

unsafe extern "C" fn cli_select_kind(obj: *mut PyObject, ta: *mut SelectArg) -> c_int {
    let ta = &*ta;
    let kind = classify(ta.ms, ta.cli, obj);
    if kind.is_null() {
        return -1;
    }
    let _kind = Owned(kind);
    match NyObjectClassifier_Compare(ta.cli, kind, ta.kind, ta.cmp) {
        -1 => -1,
        0 => 0,
        _ => {
            if py::PyList_Append(ta.ret, obj) == -1 {
                -1
            } else {
                0
            }
        }
    }
}

/// `C.select(X, kind, cmp) -> list`: the objects in X whose kind compares
/// to `kind` as `cmp` (one of < <= == != > >=).
#[cfg_attr(ported = "cli_select", no_mangle)]
pub unsafe extern "C" fn cli_select(self_: *mut NyObjectClassifierObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms = module_state(self_);
        let mut x: *mut PyObject = null_mut();
        let mut kind: *mut PyObject = null_mut();
        let mut cmp: *mut PyObject = null_mut();
        if py::PyArg_ParseTuple(
            args,
            c"OOO:select".as_ptr(),
            &mut x as *mut _,
            &mut kind as *mut _,
            &mut cmp as *mut _,
        ) == 0
        {
            return null_mut();
        }
        let cmp = cli_cmp_as_int(cmp);
        if cmp == -1 {
            return null_mut();
        }
        if !(0..=CLI_MAX as c_int).contains(&cmp) {
            py::PyErr_SetString(py::PyExc_ValueError, c"Invalid value of cmp argument.".as_ptr());
            return null_mut();
        }
        if !(cmp == CLI_EQ as c_int || cmp == CLI_NE as c_int || (*(*self_).def).cmp_le.is_some()) {
            py::PyErr_SetString(py::PyExc_ValueError, c"This classifier supports only equality selection.".as_ptr());
            return null_mut();
        }
        let kind = memoized_kind(ms, self_, kind);
        if kind.is_null() {
            return null_mut();
        }
        let _kind = Owned(kind);
        let mat = iterable_materialize_ordered(ms, x);
        if mat.is_null() {
            return null_mut();
        }
        let _mat = Owned(mat);
        let mut ta = SelectArg { cli: self_, ms, kind, ret: py::PyList_New(0), cmp };
        if ta.ret.is_null() {
            return null_mut();
        }
        if iterable_iterate(ms, mat, as_visitproc!(cli_select_kind, SelectArg), (&raw mut ta).cast()) == -1 {
            py::Py_DECREF(ta.ret);
            return null_mut();
        }
        ta.ret
    })
}
check_sig!(cli_select: Method);

#[repr(C)]
struct EPartitionArg {
    cli: *mut NyObjectClassifierObject,
    ms: *mut HeapycState,
    emap: *mut NyNodeGraphObject,
}

unsafe extern "C" fn cli_epartition_iter(obj: *mut PyObject, ta: *mut EPartitionArg) -> c_int {
    let ta = &*ta;
    let kind = classify(ta.ms, ta.cli, obj);
    if kind.is_null() {
        return -1;
    }
    let _kind = Owned(kind);
    if NyNodeGraph_AddEdge(ta.emap, kind, obj) == -1 {
        -1
    } else {
        0
    }
}

/// `C.epartition(X) -> NodeGraph`: edges from each kind to its objects.
#[cfg_attr(ported = "cli_epartition", no_mangle)]
pub unsafe extern "C" fn cli_epartition(self_: *mut NyObjectClassifierObject, iterable: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms = module_state(self_);
        let mat = iterable_materialize_ordered(ms, iterable);
        if mat.is_null() {
            return null_mut();
        }
        let _mat = Owned(mat);
        let mut ta = EPartitionArg { cli: self_, ms, emap: NyNodeGraph_New(ms) };
        if ta.emap.is_null() {
            return null_mut();
        }
        if iterable_iterate(ms, mat, as_visitproc!(cli_epartition_iter, EPartitionArg), (&raw mut ta).cast()) == -1 {
            py::Py_DECREF(ta.emap.cast());
            return null_mut();
        }
        ta.emap.cast()
    })
}
check_sig!(cli_epartition: Method);

/// `C.classify(obj) -> kind`
#[cfg_attr(ported = "cli_classify", no_mangle)]
pub unsafe extern "C" fn cli_classify(self_: *mut NyObjectClassifierObject, object: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe { classify(module_state(self_), self_, object) })
}
check_sig!(cli_classify: Method);

#[repr(C)]
struct PartitionArg {
    cli: *mut NyObjectClassifierObject,
    ms: *mut HeapycState,
    map: *mut PyObject,
}

unsafe extern "C" fn cli_partition_iter(obj: *mut PyObject, ta: *mut PartitionArg) -> c_int {
    let ta = &*ta;
    let kind = classify(ta.ms, ta.cli, obj);
    if kind.is_null() {
        return -1;
    }
    let _kind = Owned(kind);
    // kind may have a Python-level __hash__ (a metaclass from cli_type), so
    // this is not NY_ASSERT_IMMUTABLE_BUILTIN territory.
    let mut list: *mut PyObject = null_mut();
    if py::PyDict_GetItemRef(ta.map, kind, &mut list) == -1 {
        return -1;
    }
    if list.is_null() {
        let new_list = Owned(py::PyList_New(0));
        if new_list.0.is_null() || PyDict_SetDefaultRef(ta.map, kind, new_list.0, &mut list) == -1 {
            return -1;
        }
    }
    let list = Owned(list);
    py::PyList_Append(list.0, obj)
}

/// `C.partition(X) -> dict`: kind -> list of the objects of that kind.
#[cfg_attr(ported = "cli_partition", no_mangle)]
pub unsafe extern "C" fn cli_partition(self_: *mut NyObjectClassifierObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms = module_state(self_);
        let mut iterable: *mut PyObject = null_mut();
        if py::PyArg_ParseTuple(args, c"O:partition".as_ptr(), &mut iterable as *mut _) == 0 {
            return null_mut();
        }
        let mat = iterable_materialize_ordered(ms, iterable);
        if mat.is_null() {
            return null_mut();
        }
        let _mat = Owned(mat);
        let mut ta = PartitionArg { cli: self_, ms, map: py::PyDict_New() };
        if ta.map.is_null() {
            return null_mut();
        }
        if iterable_iterate(ms, mat, as_visitproc!(cli_partition_iter, PartitionArg), (&raw mut ta).cast()) == -1 {
            py::Py_DECREF(ta.map);
            return null_mut();
        }
        ta.map
    })
}
check_sig!(cli_partition: Method);
