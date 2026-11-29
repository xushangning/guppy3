//! Iterating and materializing arbitrary iterables (from src/heapy/heapyc.c).

use std::ffi::c_int;
use std::ptr::null_mut;

use pyo3_ffi as py;
use pyo3_ffi::PyObject;

use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::util::Owned;

type Visit = Option<unsafe extern "C" fn(*mut PyObject, *mut std::ffi::c_void) -> c_int>;

/// Call `visit(item, arg)` for each item of `v` (node set, heap view, list or
/// any iterable). Stops early when visit returns 1; -1 is an error.
#[cfg_attr(ported = "iterable_iterate", no_mangle)]
pub unsafe extern "C" fn iterable_iterate(ms: *mut HeapycState, v: *mut PyObject, visit: Visit, arg: *mut std::ffi::c_void) -> c_int {
    ffi_guard(|| unsafe {
        let visit_fn = visit.expect("iterable_iterate: NULL visit");
        if py::PyObject_TypeCheck(v, (*(*ms).nodeset_exports).nodeset_type) != 0 {
            return NyNodeSet_iterate(v.cast(), visit, arg);
        }
        if py::PyObject_TypeCheck(v, (*ms).HeapView_Type) != 0 {
            return NyHeapView_iterate(v.cast(), visit, arg);
        }
        if py::PyList_Check(v) != 0 {
            // Index-based: a bit faster than the general iterator.
            let mut i = 0;
            while i < py::PyList_GET_SIZE(v) {
                let item = py::PyList_GetItemRef(v, i);
                if item.is_null() {
                    return -1;
                }
                let r = visit_fn(item, arg);
                py::Py_DECREF(item);
                match r {
                    -1 => return -1,
                    1 => break,
                    _ => i += 1,
                }
            }
            return 0;
        }
        let it = py::PyObject_GetIter(v);
        if it.is_null() {
            return -1;
        }
        let _it = Owned(it);
        loop {
            let item = py::PyIter_Next(it);
            if item.is_null() {
                return if py::PyErr_Occurred().is_null() { 0 } else { -1 };
            }
            let r = visit_fn(item, arg);
            py::Py_DECREF(item);
            match r {
                -1 => return -1,
                1 => return 0,
                _ => {}
            }
        }
    })
}
check_sig!(iterable_iterate: unsafe extern "C" fn(*mut HeapycState, *mut PyObject, Visit, *mut std::ffi::c_void) -> c_int);

unsafe extern "C" fn iterable_materialize_rec(obj: *mut PyObject, arg: *mut NyNodeSetObject) -> c_int {
    if NyNodeSet_setobj(arg, obj) == -1 {
        -1
    } else {
        0
    }
}

/// An immutable node set of the items of `v`. Iterating may run Python
/// code, so callers get a snapshot that later code cannot change.
#[cfg_attr(ported = "iterable_materialize", no_mangle)]
pub unsafe extern "C" fn iterable_materialize(ms: *mut HeapycState, v: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ex = &*(*ms).nodeset_exports;
        if py::PyObject_TypeCheck(v, ex.immnodeset_type) != 0 {
            return py::Py_NewRef(v);
        }
        if py::PyObject_TypeCheck(v, ex.mutnodeset_type) != 0 {
            return NyImmNodeSet_NewCopy(v.cast()).cast();
        }
        let mut repl = NyMutNodeSet_New(ex.ms);
        if repl.is_null() {
            return null_mut();
        }
        if iterable_iterate(ms, v, as_visitproc!(iterable_materialize_rec, NyNodeSetObject), repl.cast()) == -1
            || NyNodeSet_be_immutable(&mut repl) == -1
        {
            py::Py_XDECREF(repl.cast());
            return null_mut();
        }
        repl.cast()
    })
}
check_sig!(iterable_materialize: unsafe extern "C" fn(*mut HeapycState, *mut PyObject) -> *mut PyObject);

/// Like iterable_materialize, but keeps the order of sequences (as a tuple).
#[cfg_attr(ported = "iterable_materialize_ordered", no_mangle)]
pub unsafe extern "C" fn iterable_materialize_ordered(ms: *mut HeapycState, v: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        if py::PyTuple_Check(v) != 0 {
            py::Py_NewRef(v)
        } else if py::PyObject_TypeCheck(v, (*(*ms).nodeset_exports).nodeset_type) != 0 {
            iterable_materialize(ms, v)
        } else {
            py::PySequence_Tuple(v)
        }
    })
}
check_sig!(iterable_materialize_ordered: unsafe extern "C" fn(*mut HeapycState, *mut PyObject) -> *mut PyObject);

/// `gc.get_objects()`
#[cfg_attr(ported = "gc_get_objects", no_mangle)]
pub unsafe extern "C" fn gc_get_objects(ms: *mut HeapycState) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let name = Owned(py::PyUnicode_FromString(c"get_objects".as_ptr()));
        if name.0.is_null() {
            return null_mut();
        }
        py::PyObject_CallMethodNoArgs((*ms).gc_mod, name.0)
    })
}
check_sig!(gc_get_objects: unsafe extern "C" fn(*mut HeapycState) -> *mut PyObject);
