//! NodeGraph methods (from src/heapy/nodegraph.c).

use std::ffi::{c_int, c_void};
use std::ptr::{null, null_mut};

use pyo3_ffi as py;
use pyo3_ffi::{PyObject, PyTypeObject};

use crate::ffi::*;
use crate::guard::ffi_guard;

type Method = unsafe extern "C" fn(*mut NyNodeGraphObject, *mut PyObject) -> *mut PyObject;
type Getter = unsafe extern "C" fn(*mut NyNodeGraphObject, *mut c_void) -> *mut PyObject;

macro_rules! as_visitproc {
    ($f:expr, $arg:ty) => {
        Some(std::mem::transmute::<
            unsafe extern "C" fn(*mut PyObject, *mut $arg) -> c_int,
            unsafe extern "C" fn(*mut PyObject, *mut c_void) -> c_int,
        >($f))
    };
}

struct Owned(*mut PyObject);

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { py::Py_XDECREF(self.0) };
    }
}

/// `NodeGraph(iterable=None, is_mapping=False)`: tp_new.
#[cfg_attr(ported = "ng_new", no_mangle)]
pub unsafe extern "C" fn ng_new(type_: *mut PyTypeObject, args: *mut PyObject, kwds: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mut iterable: *mut PyObject = null_mut();
        let mut is_mapping: *mut PyObject = null_mut();
        let kwlist = [c"iterable".as_ptr(), c"is_mapping".as_ptr(), null()];
        if py::PyArg_ParseTupleAndKeywords(
            args,
            kwds,
            c"|OO:NodeGraph.__new__".as_ptr(),
            kwlist.as_ptr(),
            &mut iterable as *mut *mut PyObject,
            &mut is_mapping as *mut *mut PyObject,
        ) == 0
        {
            return null_mut();
        }
        let ng = NyNodeGraph_SubtypeNew(type_);
        if ng.is_null() {
            return null_mut();
        }
        if !is_mapping.is_null() {
            match py::PyObject_IsTrue(is_mapping) {
                -1 => {
                    py::Py_DECREF(ng.cast());
                    return null_mut();
                }
                0 => {}
                _ => (*ng).is_mapping = 1,
            }
        }
        if !iterable.is_null() && iterable != py::Py_None() && NyNodeGraph_Update(ng, iterable) == -1 {
            py::Py_DECREF(ng.cast());
            return null_mut();
        }
        ng.cast()
    })
}
check_sig!(ng_new: unsafe extern "C" fn(*mut PyTypeObject, *mut PyObject, *mut PyObject) -> *mut PyObject);

/// A new node set with the graph's hiding tag holding one end of every edge.
unsafe fn edge_ends(ng: *mut NyNodeGraphObject, end: fn(&NyNodeGraphEdge) -> *mut PyObject) -> *mut PyObject {
    let ns = NyMutNodeSet_NewHiding((*(*(*ng).ms).nodeset_exports).ms, (*ng)._hiding_tag_);
    if ns.is_null() {
        return null_mut();
    }
    for i in 0..(*ng).used_size {
        if NyNodeSet_setobj(ns, end(&*(*ng).edges.offset(i))) == -1 {
            py::Py_DECREF(ns.cast());
            return null_mut();
        }
    }
    ns.cast()
}

/// Getter `NG.domain`: the set of edge sources.
#[cfg_attr(ported = "ng_get_domain", no_mangle)]
pub unsafe extern "C" fn ng_get_domain(ng: *mut NyNodeGraphObject, _closure: *mut c_void) -> *mut PyObject {
    ffi_guard(|| unsafe { edge_ends(ng, |e| e.src) })
}
check_sig!(ng_get_domain: Getter);

/// Getter `NG.range`: the set of edge targets.
#[cfg_attr(ported = "ng_get_range", no_mangle)]
pub unsafe extern "C" fn ng_get_range(ng: *mut NyNodeGraphObject, _closure: *mut c_void) -> *mut PyObject {
    ffi_guard(|| unsafe { edge_ends(ng, |e| e.tgt) })
}
check_sig!(ng_get_range: Getter);

/// Edges with source `key`, as a slice into the (sorted) edge array.
/// None with an exception set on error.
unsafe fn region<'a>(ng: *mut NyNodeGraphObject, key: *mut PyObject) -> Option<&'a [NyNodeGraphEdge]> {
    let mut lo: *mut NyNodeGraphEdge = null_mut();
    let mut hi: *mut NyNodeGraphEdge = null_mut();
    if NyNodeGraph_Region(ng, key, &mut lo, &mut hi) == -1 {
        return None;
    }
    Some(if lo.is_null() { &[] } else { std::slice::from_raw_parts(lo, hi.offset_from(lo) as usize) })
}

#[repr(C)]
struct RITravArg {
    ng: *mut NyNodeGraphObject,
    hs: *mut NyNodeSetObject,
}

unsafe extern "C" fn ng_relimg_trav(obj: *mut PyObject, ta: *mut RITravArg) -> c_int {
    let Some(edges) = region((*ta).ng, obj) else { return -1 };
    for e in edges {
        if NyNodeSet_setobj((*ta).hs, e.tgt) == -1 {
            return -1;
        }
    }
    0
}

/// `NG.relimg(S)`: targets of the edges whose source is in S.
#[cfg_attr(ported = "ng_relimg", no_mangle)]
pub unsafe extern "C" fn ng_relimg(ng: *mut NyNodeGraphObject, s: *mut PyObject) -> *mut NyNodeSetObject {
    ffi_guard(|| unsafe {
        let mat = iterable_materialize_ordered((*ng).ms, s);
        if mat.is_null() {
            return null_mut();
        }
        let _mat = Owned(mat);
        let mut ta = RITravArg {
            ng,
            hs: NyMutNodeSet_NewHiding((*(*(*ng).ms).nodeset_exports).ms, (*ng)._hiding_tag_),
        };
        if ta.hs.is_null() {
            return null_mut();
        }
        ng_maybesortetc(ng);
        if iterable_iterate((*ng).ms, mat, as_visitproc!(ng_relimg_trav, RITravArg), (&raw mut ta).cast()) == -1 {
            py::Py_DECREF(ta.hs.cast());
            return null_mut();
        }
        ta.hs
    })
}
check_sig!(ng_relimg: unsafe extern "C" fn(*mut NyNodeGraphObject, *mut PyObject) -> *mut NyNodeSetObject);

#[repr(C)]
struct DCTravArg {
    ng: *mut NyNodeGraphObject,
    ret: c_int,
}

unsafe extern "C" fn ng_dc_trav(obj: *mut PyObject, ta: *mut DCTravArg) -> c_int {
    match region((*ta).ng, obj) {
        None => -1,
        Some([]) => {
            (*ta).ret = 0;
            1 // stop iterating
        }
        Some(_) => 0,
    }
}

/// `NG.domain_covers(X) -> bool`: whether every element of X has an edge.
#[cfg_attr(ported = "ng_domain_covers", no_mangle)]
pub unsafe extern "C" fn ng_domain_covers(ng: *mut NyNodeGraphObject, x: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mat = iterable_materialize_ordered((*ng).ms, x);
        if mat.is_null() {
            return null_mut();
        }
        let _mat = Owned(mat);
        let mut ta = DCTravArg { ng, ret: 1 };
        if iterable_iterate((*ng).ms, mat, as_visitproc!(ng_dc_trav, DCTravArg), (&raw mut ta).cast()) == -1 {
            return null_mut();
        }
        py::Py_NewRef(if ta.ret != 0 { py::Py_True() } else { py::Py_False() })
    })
}
check_sig!(ng_domain_covers: Method);

/// `NG.clear()`
#[cfg_attr(ported = "ng_clear_method", no_mangle)]
pub unsafe extern "C" fn ng_clear_method(ng: *mut NyNodeGraphObject, _arg: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        NyNodeGraph_Clear(ng);
        py::Py_NewRef(py::Py_None())
    })
}
check_sig!(ng_clear_method: Method);
