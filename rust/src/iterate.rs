//! Iterating and materializing arbitrary iterables (from src/heapy/heapyc.c).

use std::ffi::c_int;
use std::ptr::null_mut;

use pyo3::ffi as py;
use pyo3::ffi::PyObject;

use crate::ffi::*;
#[allow(unused_imports)]
use crate::sets::NyImmNodeSet_NewCopy;
#[allow(unused_imports)]
use crate::sets::NyMutNodeSet_New;
#[allow(unused_imports)]
use crate::sets::NyNodeSet_be_immutable;
#[allow(unused_imports)]
use crate::sets::NyNodeSet_iterate;
#[allow(unused_imports)]
use crate::sets::NyNodeSet_setobj;
#[allow(unused_imports)]
use crate::xt::NyHeapView_iterate;
use crate::guard::ffi_guard;
use crate::util::Owned;

type Visit = Option<unsafe extern "C" fn(*mut PyObject, *mut std::ffi::c_void) -> c_int>;

/// Call `visit(item, arg)` for each item of `v` (node set, heap view, list or
/// any iterable). Stops early when visit returns 1; -1 is an error.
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

unsafe extern "C" fn iterable_materialize_rec(obj: *mut PyObject, arg: *mut NyNodeSetObject) -> c_int {
    if NyNodeSet_setobj(arg, obj) == -1 {
        -1
    } else {
        0
    }
}

/// An immutable node set of the items of `v`. Iterating may run Python
/// code, so callers get a snapshot that later code cannot change.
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

/// Like iterable_materialize, but keeps the order of sequences (as a tuple).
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

/// `gc.get_objects()`
pub unsafe extern "C" fn gc_get_objects(ms: *mut HeapycState) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let name = Owned(py::PyUnicode_FromString(c"get_objects".as_ptr()));
        if name.0.is_null() {
            return null_mut();
        }
        py::PyObject_CallMethodNoArgs((*ms).gc_mod, name.0)
    })
}

// ---- safe interface -----------------------------------------------------------

use pyo3::prelude::*;
use pyo3::types::{PyList, PyTuple};

use crate::sets::{is_immnodeset, is_mutnodeset, is_nodeset, NodeSet};
use crate::visit::{with_visitor, Flow};

/// Call `f` for each item of `v` (node set, heap view, list or any
/// iterable) until it breaks. Returns whether it ran to the end.
pub fn for_each_item<'py>(v: &Bound<'py, PyAny>, mut f: impl FnMut(Borrowed<'_, 'py, PyAny>) -> Flow) -> PyResult<bool> {
    let py = v.py();
    if let Some(ns) = NodeSet::of(v) {
        return ns.for_each(f);
    }
    // SAFETY: the heapyc state's type pointer is set at module init.
    if unsafe { py::PyObject_TypeCheck(v.as_ptr(), (*crate::util::state()).HeapView_Type) } != 0 {
        // SAFETY: v is a HeapView; NyHeapView_iterate calls visit per object.
        return with_visitor(py, f, |visit, arg| unsafe { NyHeapView_iterate(v.as_ptr().cast(), Some(visit), arg) });
    }
    if let Ok(list) = v.cast::<PyList>() {
        // Index-based: a bit faster than the general iterator, and tolerates
        // the list changing size.
        let mut i = 0;
        while i < list.len() {
            let item = list.get_item(i)?;
            if f(item.as_borrowed())?.is_break() {
                return Ok(false);
            }
            i += 1;
        }
        return Ok(true);
    }
    for item in v.try_iter()? {
        if f(item?.as_borrowed())?.is_break() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// An immutable node set of the items of `v`. Iterating may run Python
/// code, so callers get a snapshot that later code cannot change.
pub fn materialize<'py>(v: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    if is_immnodeset(v) {
        return Ok(v.clone());
    }
    if is_mutnodeset(v) {
        return Ok(NodeSet::of(v).expect("a mutable node set").immutable_copy()?.into_any());
    }
    let ns = NodeSet::new(v.py())?;
    for_each_item(v, |item| ns.insert(&item).map(|_| std::ops::ControlFlow::Continue(())))?;
    Ok(ns.freeze()?.into_any())
}

/// Like [`materialize`], but keeps the order of sequences (as a tuple).
pub fn materialize_ordered<'py>(v: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    if v.is_instance_of::<PyTuple>() {
        Ok(v.clone())
    } else if is_nodeset(v) {
        materialize(v)
    } else {
        // SAFETY: PySequence_Tuple returns a new reference or NULL.
        unsafe { Bound::from_owned_ptr_or_err(v.py(), py::PySequence_Tuple(v.as_ptr())) }
    }
}
