//! NodeGraph methods (from src/heapy/nodegraph.c).

use std::ffi::{c_int, c_void};
use std::ptr::{null, null_mut};

use pyo3_ffi as py;
use pyo3_ffi::{PyObject, PyTypeObject};

use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::util::{new_ref, none, Owned};

type Method = unsafe extern "C" fn(*mut NyNodeGraphObject, *mut PyObject) -> *mut PyObject;
type Getter = unsafe extern "C" fn(*mut NyNodeGraphObject, *mut c_void) -> *mut PyObject;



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
pub(crate) unsafe fn region<'a>(ng: *mut NyNodeGraphObject, key: *mut PyObject) -> Option<&'a [NyNodeGraphEdge]> {
    let mut lo: *mut NyNodeGraphEdge = null_mut();
    let mut hi: *mut NyNodeGraphEdge = null_mut();
    if NyNodeGraph_Region(ng, key, &mut lo, &mut hi) == -1 {
        return None;
    }
    Some(if lo.is_null() || lo == hi { &[] } else { std::slice::from_raw_parts(lo, hi.offset_from(lo) as usize) })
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

/// `NG.add_edge(src, tgt)`
#[cfg_attr(ported = "ng_add_edge", no_mangle)]
pub unsafe extern "C" fn ng_add_edge(ng: *mut NyNodeGraphObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mut src: *mut PyObject = null_mut();
        let mut tgt: *mut PyObject = null_mut();
        if py::PyArg_ParseTuple(args, c"OO:".as_ptr(), &mut src as *mut _, &mut tgt as *mut _) == 0
            || NyNodeGraph_AddEdge(ng, src, tgt) == -1
        {
            return null_mut();
        }
        none()
    })
}
check_sig!(ng_add_edge: Method);

/// `NG.update(iterable of edges)`
#[cfg_attr(ported = "ng_update", no_mangle)]
pub unsafe extern "C" fn ng_update(ng: *mut NyNodeGraphObject, arg: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        if NyNodeGraph_Update(ng, arg) == -1 {
            return null_mut();
        }
        none()
    })
}
check_sig!(ng_update: Method);

/// `NG.updated(iterable) -> NodeGraph`: an updated copy.
#[cfg_attr(ported = "ng_updated", no_mangle)]
pub unsafe extern "C" fn ng_updated(ng: *mut NyNodeGraphObject, arg: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let copy = NyNodeGraph_Copy(ng);
        if copy.is_null() {
            return null_mut();
        }
        if NyNodeGraph_Update(copy, arg) == -1 {
            py::Py_DECREF(copy.cast());
            return null_mut();
        }
        copy.cast()
    })
}
check_sig!(ng_updated: Method);

/// `NG.copy() -> NodeGraph`
#[cfg_attr(ported = "ng_copy", no_mangle)]
pub unsafe extern "C" fn ng_copy(ng: *mut NyNodeGraphObject, _notused: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe { NyNodeGraph_Copy(ng).cast() })
}
check_sig!(ng_copy: Method);

/// tp_iter: iterator over the (sorted) edges as (src, tgt) tuples.
#[cfg_attr(ported = "ng_iter", no_mangle)]
pub unsafe extern "C" fn ng_iter(v: *mut NyNodeGraphObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let iter = py::_PyObject_GC_New((*(*v).ms).NodeGraphIter_Type).cast::<NyNodeGraphIterObject>();
        if iter.is_null() {
            return null_mut();
        }
        (*iter).nodegraph = new_ref(v);
        (*iter).i = 0;
        ng_maybesortetc(v);
        (*iter).oldsize = (*v).used_size;
        py::PyObject_GC_Track(iter.cast());
        iter.cast()
    })
}
check_sig!(ng_iter: unsafe extern "C" fn(*mut NyNodeGraphObject) -> *mut PyObject);

/// `NG.invert()`: reverse every edge in place.
#[cfg_attr(ported = "ng_invert", no_mangle)]
pub unsafe extern "C" fn ng_invert(ng: *mut NyNodeGraphObject, _notused: *mut c_void) -> *mut PyObject {
    ffi_guard(|| unsafe {
        if NyNodeGraph_Invert(ng) == -1 {
            return null_mut();
        }
        none()
    })
}
check_sig!(ng_invert: Getter);

/// `NG.inverted() -> NodeGraph`: a copy with every edge reversed.
#[cfg_attr(ported = "ng_inverted", no_mangle)]
pub unsafe extern "C" fn ng_inverted(ng: *mut NyNodeGraphObject, _notused: *mut c_void) -> *mut PyObject {
    ffi_guard(|| unsafe { NyNodeGraph_Inverted(ng).cast() })
}
check_sig!(ng_inverted: Getter);

/// `NG.as_flat_list() -> [src0, tgt0, src1, tgt1, ...]`
#[cfg_attr(ported = "ng_as_flat_list", no_mangle)]
pub unsafe extern "C" fn ng_as_flat_list(ng: *mut NyNodeGraphObject, _arg: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let r = py::PyList_New(0);
        if r.is_null() {
            return null_mut();
        }
        for i in 0..(*ng).used_size {
            let e = &*(*ng).edges.offset(i);
            if py::PyList_Append(r, e.src) == -1 || py::PyList_Append(r, e.tgt) == -1 {
                py::Py_DECREF(r);
                return null_mut();
            }
        }
        r
    })
}
check_sig!(ng_as_flat_list: Method);

#[repr(C)]
struct DRTravArg {
    ng: *mut NyNodeGraphObject,
    ret: *mut NyNodeGraphObject,
}

unsafe extern "C" fn ng_dr_trav(obj: *mut PyObject, ta: *mut DRTravArg) -> c_int {
    let Some(edges) = region((*ta).ng, obj) else { return -1 };
    for e in edges {
        if NyNodeGraph_AddEdge((*ta).ret, obj, e.tgt) == -1 {
            return -1;
        }
    }
    0
}

/// `NG.domain_restricted(X) -> NodeGraph`: the edges whose source is in X.
#[cfg_attr(ported = "ng_domain_restricted", no_mangle)]
pub unsafe extern "C" fn ng_domain_restricted(ng: *mut NyNodeGraphObject, x: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mat = iterable_materialize_ordered((*ng).ms, x);
        if mat.is_null() {
            return null_mut();
        }
        let _mat = Owned(mat);
        let mut ta = DRTravArg { ng, ret: NyNodeGraph_SiblingNew(ng) };
        if ta.ret.is_null() {
            return null_mut();
        }
        if iterable_iterate((*ng).ms, mat, as_visitproc!(ng_dr_trav, DRTravArg), (&raw mut ta).cast()) == -1 {
            py::Py_DECREF(ta.ret.cast());
            return null_mut();
        }
        ta.ret.cast()
    })
}
check_sig!(ng_domain_restricted: Method);

// ---------------------------------------------------------------------------
// NodeGraph internals (NyNodeGraph_*, nodegraph.h) and type slots
// ---------------------------------------------------------------------------

use crate::util::{py_str, visitproc_of};
use std::mem::size_of;

fn roundupsize(n: isize) -> isize {
    let mut nbits = 0;
    let mut n2 = (n as usize) >> 5;
    loop {
        n2 >>= 3;
        nbits += 3;
        if n2 == 0 {
            break;
        }
    }
    ((n >> nbits) + 1) << nbits
}

unsafe fn edges_mut<'a>(ng: *mut NyNodeGraphObject) -> &'a mut [NyNodeGraphEdge] {
    if (*ng).edges.is_null() {
        &mut []
    } else {
        std::slice::from_raw_parts_mut((*ng).edges, (*ng).used_size as usize)
    }
}

type Visit = Option<unsafe extern "C" fn(*mut PyObject, *mut c_void) -> c_int>;

// ---- NodeGraph iterator ---------------------------------------------------

#[cfg_attr(ported = "ngiter_clear", no_mangle)]
pub unsafe extern "C" fn ngiter_clear(it: *mut NyNodeGraphIterObject) -> c_int {
    let ng = std::mem::replace(&mut (*it).nodegraph, null_mut());
    py::Py_XDECREF(ng.cast());
    0
}
check_sig!(ngiter_clear: unsafe extern "C" fn(*mut NyNodeGraphIterObject) -> c_int);

#[cfg_attr(ported = "ngiter_dealloc", no_mangle)]
pub unsafe extern "C" fn ngiter_dealloc(it: *mut NyNodeGraphIterObject) {
    let tp = py::Py_TYPE(it.cast());
    py::PyObject_GC_UnTrack(it.cast());
    ngiter_clear(it);
    py::PyObject_GC_Del(it.cast());
    py::Py_DECREF(tp.cast());
}
check_sig!(ngiter_dealloc: unsafe extern "C" fn(*mut NyNodeGraphIterObject));

#[cfg_attr(ported = "ngiter_traverse", no_mangle)]
pub unsafe extern "C" fn ngiter_traverse(it: *mut NyNodeGraphIterObject, visit: Visit, arg: *mut c_void) -> c_int {
    visit!(visit, arg, py::Py_TYPE(it.cast()));
    visit!(visit, arg, (*it).nodegraph);
    0
}
check_sig!(ngiter_traverse: unsafe extern "C" fn(*mut NyNodeGraphIterObject, Visit, *mut c_void) -> c_int);

/// tp_iternext: the next edge as (src, tgt).
#[cfg_attr(ported = "ngiter_iternext", no_mangle)]
pub unsafe extern "C" fn ngiter_iternext(ngi: *mut NyNodeGraphIterObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ng = (*ngi).nodegraph;
        if (*ngi).i >= (*ng).used_size {
            return null_mut();
        }
        if (*ng).used_size != (*ngi).oldsize || (*ng).is_sorted == 0 {
            py::PyErr_SetString(py::PyExc_RuntimeError, c"nodegraph changed size during iteration".as_ptr());
            return null_mut();
        }
        let ret = py::PyTuple_New(2);
        if ret.is_null() {
            return null_mut();
        }
        let e = &*(*ng).edges.offset((*ngi).i);
        py::PyTuple_SET_ITEM(ret, 0, py::Py_NewRef(e.src));
        py::PyTuple_SET_ITEM(ret, 1, py::Py_NewRef(e.tgt));
        (*ngi).i += 1;
        ret
    })
}
check_sig!(ngiter_iternext: unsafe extern "C" fn(*mut NyNodeGraphIterObject) -> *mut PyObject);

// ---- edges --------------------------------------------------------------

/// Remove all edges.
#[cfg_attr(ported = "NyNodeGraph_Clear", no_mangle)]
pub unsafe extern "C" fn NyNodeGraph_Clear(ng: *mut NyNodeGraphObject) {
    let edges = (*ng).edges;
    let n = (*ng).used_size;
    (*ng).edges = null_mut();
    (*ng).used_size = 0;
    (*ng).allo_size = 0;
    // Release after detaching: a decref may run code that uses the graph.
    for i in 0..n {
        let e = &mut *edges.offset(i);
        py::Py_XDECREF(std::mem::replace(&mut e.src, null_mut()));
        py::Py_XDECREF(std::mem::replace(&mut e.tgt, null_mut()));
    }
    py::PyMem_Free(edges.cast());
}
check_sig!(NyNodeGraph_Clear: unsafe extern "C" fn(*mut NyNodeGraphObject));

#[cfg_attr(ported = "ng_gc_clear", no_mangle)]
pub unsafe extern "C" fn ng_gc_clear(ng: *mut NyNodeGraphObject) -> c_int {
    py::Py_XDECREF(std::mem::replace(&mut (*ng)._hiding_tag_, null_mut()));
    NyNodeGraph_Clear(ng);
    0
}
check_sig!(ng_gc_clear: unsafe extern "C" fn(*mut NyNodeGraphObject) -> c_int);

#[cfg_attr(ported = "ng_dealloc", no_mangle)]
pub unsafe extern "C" fn ng_dealloc(v: *mut PyObject) {
    if py::PyObject_CallFinalizerFromDealloc(v) != 0 {
        return; // resurrected
    }
    let tp = py::Py_TYPE(v);
    py::PyObject_GC_UnTrack(v.cast());
    ng_gc_clear(v.cast());
    ((*tp).tp_free.expect("NodeGraph type without tp_free"))(v.cast());
    py::Py_DECREF(tp.cast());
}
check_sig!(ng_dealloc: unsafe extern "C" fn(*mut PyObject));

#[cfg_attr(ported = "ng_gc_traverse", no_mangle)]
pub unsafe extern "C" fn ng_gc_traverse(ng: *mut NyNodeGraphObject, visit: Visit, arg: *mut c_void) -> c_int {
    visit!(visit, arg, py::Py_TYPE(ng.cast()));
    for e in edges_mut(ng).iter() {
        visit!(visit, arg, e.src);
        visit!(visit, arg, e.tgt);
    }
    visit!(visit, arg, (*ng)._hiding_tag_);
    0
}
check_sig!(ng_gc_traverse: unsafe extern "C" fn(*mut NyNodeGraphObject, Visit, *mut c_void) -> c_int);

/// Add an edge (new references). A repeat of the last edge is skipped
/// unless the graph preserves duplicates.
#[cfg_attr(ported = "NyNodeGraph_AddEdge", no_mangle)]
pub unsafe extern "C" fn NyNodeGraph_AddEdge(ng: *mut NyNodeGraphObject, src: *mut PyObject, tgt: *mut PyObject) -> c_int {
    let g = &mut *ng;
    if g.is_preserving_duplicates == 0 && g.used_size > 0 {
        let last = &*g.edges.offset(g.used_size - 1);
        if last.src == src && last.tgt == tgt {
            return 0;
        }
    }
    if g.used_size >= g.allo_size {
        let allo = roundupsize(g.used_size + 1);
        let edges = py::PyMem_Realloc(g.edges.cast(), allo as usize * size_of::<NyNodeGraphEdge>());
        if edges.is_null() {
            py::PyErr_NoMemory();
            return -1;
        }
        g.edges = edges.cast();
        g.allo_size = allo;
    }
    *g.edges.offset(g.used_size) = NyNodeGraphEdge { src: py::Py_NewRef(src), tgt: py::Py_NewRef(tgt) };
    g.used_size += 1;
    g.is_sorted = 0;
    0
}
check_sig!(NyNodeGraph_AddEdge: unsafe extern "C" fn(*mut NyNodeGraphObject, *mut PyObject, *mut PyObject) -> c_int);

/// Sort by (src, tgt) address (src only when preserving duplicates), drop
/// duplicate edges, and shrink the allocation (ng_sortetc).
unsafe fn sortetc(ng: *mut NyNodeGraphObject) {
    let g = &mut *ng;
    let edges = edges_mut(ng);
    if g.is_preserving_duplicates != 0 {
        edges.sort_by_key(|e| e.src as usize);
    } else {
        edges.sort_unstable_by_key(|e| (e.src as usize, e.tgt as usize));
        // Remove duplicates, releasing their references.
        let mut dst = usize::from(!edges.is_empty());
        for src in 1..edges.len() {
            let (s, t) = (edges[src].src, edges[src].tgt);
            if s == edges[dst - 1].src && t == edges[dst - 1].tgt {
                py::Py_DECREF(s);
                py::Py_DECREF(t);
            } else {
                edges[dst] = edges[src];
                dst += 1;
            }
        }
        g.used_size = dst as isize;
    }
    let trimmed = py::PyMem_Realloc(g.edges.cast(), g.used_size as usize * size_of::<NyNodeGraphEdge>());
    if !trimmed.is_null() {
        g.edges = trimmed.cast();
        g.allo_size = g.used_size;
    }
    g.is_sorted = 1;
}

/// Sort the edges if they are not sorted already.
#[cfg_attr(ported = "ng_maybesortetc", no_mangle)]
pub unsafe extern "C" fn ng_maybesortetc(ng: *mut NyNodeGraphObject) {
    if (*ng).is_sorted == 0 {
        sortetc(ng);
    }
}
check_sig!(ng_maybesortetc: unsafe extern "C" fn(*mut NyNodeGraphObject));

/// The edges with source `key`: binary search in the sorted edge array.
#[cfg_attr(ported = "NyNodeGraph_Region", no_mangle)]
pub unsafe extern "C" fn NyNodeGraph_Region(
    ng: *mut NyNodeGraphObject,
    key: *mut PyObject,
    lop: *mut *mut NyNodeGraphEdge,
    hip: *mut *mut NyNodeGraphEdge,
) -> c_int {
    ng_maybesortetc(ng);
    let edges = edges_mut(ng);
    let k = key as usize;
    let lo = edges.partition_point(|e| (e.src as usize) < k);
    let hi = lo + edges[lo..].partition_point(|e| e.src as usize == k);
    let base = (*ng).edges;
    if base.is_null() {
        *lop = base;
        *hip = base;
    } else {
        *lop = base.add(lo);
        *hip = base.add(hi);
    }
    0
}
check_sig!(NyNodeGraph_Region: unsafe extern "C" fn(*mut NyNodeGraphObject, *mut PyObject, *mut *mut NyNodeGraphEdge, *mut *mut NyNodeGraphEdge) -> c_int);

#[repr(C)]
struct AETravArg {
    ng: *mut NyNodeGraphObject,
    tgt: *mut PyObject,
}

unsafe extern "C" fn ng_add_edges_n1_trav(obj: *mut PyObject, ta: *mut AETravArg) -> c_int {
    if NyNodeGraph_AddEdge((*ta).ng, obj, (*ta).tgt) == -1 {
        -1
    } else {
        0
    }
}

/// `NG.add_edges_n1(srcs, tgt)`: an edge from each src to tgt.
#[cfg_attr(ported = "ng_add_edges_n1", no_mangle)]
pub unsafe extern "C" fn ng_add_edges_n1(ng: *mut NyNodeGraphObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mut it: *mut PyObject = null_mut();
        let mut ta = AETravArg { ng, tgt: null_mut() };
        if py::PyArg_ParseTuple(args, c"OO:".as_ptr(), &mut it as *mut _, &mut ta.tgt as *mut _) == 0 {
            return null_mut();
        }
        let mat = iterable_materialize_ordered((*ng).ms, it);
        if mat.is_null() {
            return null_mut();
        }
        let _mat = Owned(mat);
        if iterable_iterate((*ng).ms, mat, as_visitproc!(ng_add_edges_n1_trav, AETravArg), (&raw mut ta).cast()) == -1 {
            return null_mut();
        }
        none()
    })
}
check_sig!(ng_add_edges_n1: Method);

// ---- constructors and whole-graph operations ------------------------------

#[cfg_attr(ported = "NyNodeGraph_SubtypeNew", no_mangle)]
pub unsafe extern "C" fn NyNodeGraph_SubtypeNew(type_: *mut PyTypeObject) -> *mut NyNodeGraphObject {
    let ms: *mut HeapycState = NyType_AssertModuleState(type_, &raw mut heapyc_def).cast();
    let ng = ((*type_).tp_alloc.expect("NodeGraph type without tp_alloc"))(type_, 1).cast::<NyNodeGraphObject>();
    if ng.is_null() {
        return null_mut();
    }
    let g = &mut *ng;
    g.ms = ms;
    g._hiding_tag_ = null_mut();
    g.allo_size = 0;
    g.used_size = 0;
    g.is_sorted = 0;
    g.is_mapping = 0;
    g.is_preserving_duplicates = 0;
    g.edges = null_mut();
    ng
}
check_sig!(NyNodeGraph_SubtypeNew: unsafe extern "C" fn(*mut PyTypeObject) -> *mut NyNodeGraphObject);

/// An empty graph of the same type and behaviour (hiding tag, flags).
#[cfg_attr(ported = "NyNodeGraph_SiblingNew", no_mangle)]
pub unsafe extern "C" fn NyNodeGraph_SiblingNew(ng: *mut NyNodeGraphObject) -> *mut NyNodeGraphObject {
    let cp = NyNodeGraph_SubtypeNew(py::Py_TYPE(ng.cast()));
    if cp.is_null() {
        return null_mut();
    }
    let he = (*ng)._hiding_tag_;
    py::Py_XINCREF(he);
    py::Py_XDECREF(std::mem::replace(&mut (*cp)._hiding_tag_, he));
    (*cp).is_mapping = (*ng).is_mapping;
    (*cp).is_preserving_duplicates = (*ng).is_preserving_duplicates;
    cp
}
check_sig!(NyNodeGraph_SiblingNew: unsafe extern "C" fn(*mut NyNodeGraphObject) -> *mut NyNodeGraphObject);

#[cfg_attr(ported = "NyNodeGraph_Copy", no_mangle)]
pub unsafe extern "C" fn NyNodeGraph_Copy(ng: *mut NyNodeGraphObject) -> *mut NyNodeGraphObject {
    let cp = NyNodeGraph_SiblingNew(ng);
    if cp.is_null() {
        return null_mut();
    }
    if NyNodeGraph_Update(cp, ng.cast()) == -1 {
        py::Py_DECREF(cp.cast());
        return null_mut();
    }
    cp
}
check_sig!(NyNodeGraph_Copy: unsafe extern "C" fn(*mut NyNodeGraphObject) -> *mut NyNodeGraphObject);

#[cfg_attr(ported = "NyNodeGraph_Invert", no_mangle)]
pub unsafe extern "C" fn NyNodeGraph_Invert(ng: *mut NyNodeGraphObject) -> c_int {
    for e in edges_mut(ng) {
        std::mem::swap(&mut e.src, &mut e.tgt);
    }
    (*ng).is_sorted = 0;
    0
}
check_sig!(NyNodeGraph_Invert: unsafe extern "C" fn(*mut NyNodeGraphObject) -> c_int);

#[cfg_attr(ported = "NyNodeGraph_Inverted", no_mangle)]
pub unsafe extern "C" fn NyNodeGraph_Inverted(ng: *mut NyNodeGraphObject) -> *mut NyNodeGraphObject {
    let ob = NyNodeGraph_Copy(ng);
    if ob.is_null() {
        return null_mut();
    }
    if NyNodeGraph_Invert(ob) == -1 {
        py::Py_DECREF(ob.cast());
        return null_mut();
    }
    ob
}
check_sig!(NyNodeGraph_Inverted: unsafe extern "C" fn(*mut NyNodeGraphObject) -> *mut NyNodeGraphObject);

/// Exchange the contents of two graphs with the same behaviour.
#[cfg_attr(ported = "NyNodeGraph_Swap", no_mangle)]
pub unsafe extern "C" fn NyNodeGraph_Swap(a: *mut NyNodeGraphObject, b: *mut NyNodeGraphObject) -> c_int {
    let (a, b) = (&mut *a, &mut *b);
    if a.is_mapping != b.is_mapping || a.is_preserving_duplicates != b.is_preserving_duplicates {
        py::PyErr_SetString(py::PyExc_ValueError, c"swap: nodegraphs have different behavior".as_ptr());
        return -1;
    }
    std::mem::swap(&mut a._hiding_tag_, &mut b._hiding_tag_);
    std::mem::swap(&mut a.edges, &mut b.edges);
    std::mem::swap(&mut a.used_size, &mut b.used_size);
    std::mem::swap(&mut a.allo_size, &mut b.allo_size);
    std::mem::swap(&mut a.is_sorted, &mut b.is_sorted);
    0
}
check_sig!(NyNodeGraph_Swap: unsafe extern "C" fn(*mut NyNodeGraphObject, *mut NyNodeGraphObject) -> c_int);

unsafe extern "C" fn ng_update_visit(obj: *mut PyObject, ng: *mut NyNodeGraphObject) -> c_int {
    if py::PyTuple_Check(obj) == 0 || py::PyTuple_GET_SIZE(obj) != 2 {
        py::PyErr_SetString(py::PyExc_TypeError, c"update: right argument must be sequence of 2-tuples".as_ptr());
        return -1;
    }
    if NyNodeGraph_AddEdge(ng, py::PyTuple_GET_ITEM(obj, 0), py::PyTuple_GET_ITEM(obj, 1)) == -1 {
        -1
    } else {
        0
    }
}

/// Add the edges of `u`, an iterable of (src, tgt) pairs (e.g. a NodeGraph).
#[cfg_attr(ported = "NyNodeGraph_Update", no_mangle)]
pub unsafe extern "C" fn NyNodeGraph_Update(a: *mut NyNodeGraphObject, u: *mut PyObject) -> c_int {
    let mat = iterable_materialize_ordered((*a).ms, u);
    if mat.is_null() {
        return -1;
    }
    let _mat = Owned(mat);
    iterable_iterate((*a).ms, mat, as_visitproc!(ng_update_visit, NyNodeGraphObject), a.cast())
}
check_sig!(NyNodeGraph_Update: unsafe extern "C" fn(*mut NyNodeGraphObject, *mut PyObject) -> c_int);

#[cfg_attr(ported = "NyNodeGraph_New", no_mangle)]
pub unsafe extern "C" fn NyNodeGraph_New(ms: *mut HeapycState) -> *mut NyNodeGraphObject {
    NyNodeGraph_SubtypeNew((*ms).NodeGraph_Type)
}
check_sig!(NyNodeGraph_New: unsafe extern "C" fn(*mut HeapycState) -> *mut NyNodeGraphObject);

// ---- heapdef hooks: how HeapView sizes, traverses and relates NodeGraphs ---

#[cfg_attr(ported = "nodegraph_size", no_mangle)]
pub unsafe extern "C" fn nodegraph_size(obj: *mut PyObject) -> usize {
    let mut z = (*py::Py_TYPE(obj)).tp_basicsize as usize
        + (*obj.cast::<NyNodeGraphObject>()).allo_size as usize * size_of::<NyNodeGraphEdge>();
    if py::PyObject_IS_GC(obj) != 0 {
        z += size_of::<PyGC_Head>();
    }
    z
}
check_sig!(nodegraph_size: unsafe extern "C" fn(*mut PyObject) -> usize);

#[cfg_attr(ported = "nodegraph_traverse", no_mangle)]
pub unsafe extern "C" fn nodegraph_traverse(t: *mut NyHeapTraverse) -> c_int {
    let t = &*t;
    let ng = t.obj.cast::<NyNodeGraphObject>();
    if t._hiding_tag_ != (*ng)._hiding_tag_ {
        let trav = (*py::Py_TYPE(t.obj)).tp_traverse.expect("NodeGraph without tp_traverse");
        return trav(t.obj, visitproc_of(t.visit), t.arg);
    }
    0
}
check_sig!(nodegraph_traverse: unsafe extern "C" fn(*mut NyHeapTraverse) -> c_int);

#[cfg_attr(ported = "nodegraph_relate", no_mangle)]
pub unsafe extern "C" fn nodegraph_relate(r: *mut NyHeapRelate) -> c_int {
    let rr = &*r;
    let visit = rr.visit.expect("NULL relate visit");
    for (i, e) in edges_mut(rr.src.cast()).iter().enumerate() {
        if rr.tgt == e.src && visit(NYHR_INTERATTR, py_str(&format!("edges[{i}].src")), r) != 0 {
            return 0;
        }
        if rr.tgt == e.tgt && visit(NYHR_INTERATTR, py_str(&format!("edges[{i}].tgt")), r) != 0 {
            return 0;
        }
    }
    0
}
check_sig!(nodegraph_relate: unsafe extern "C" fn(*mut NyHeapRelate) -> c_int);

// ---- mapping protocol -----------------------------------------------------

/// mp_length: number of edges (after removing duplicates).
#[cfg_attr(ported = "ng_length", no_mangle)]
pub unsafe extern "C" fn ng_length(ng: *mut PyObject) -> isize {
    ng_maybesortetc(ng.cast());
    (*ng.cast::<NyNodeGraphObject>()).used_size
}
check_sig!(ng_length: unsafe extern "C" fn(*mut PyObject) -> isize);

/// mp_subscript: the target (mapping) or tuple of targets of `obj`.
#[cfg_attr(ported = "ng_subscript", no_mangle)]
pub unsafe extern "C" fn ng_subscript(ng: *mut NyNodeGraphObject, obj: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        ng_maybesortetc(ng);
        let Some(edges) = region(ng, obj) else { return null_mut() };
        if (*ng).is_mapping != 0 {
            return match edges {
                [] => {
                    py::PyErr_SetObject(py::PyExc_KeyError, obj);
                    null_mut()
                }
                [e] => py::Py_NewRef(e.tgt),
                _ => {
                    py::PyErr_SetString(py::PyExc_ValueError, c"Ambiguos mapping".as_ptr());
                    null_mut()
                }
            };
        }
        let ret = py::PyTuple_New(edges.len() as isize);
        if ret.is_null() {
            return null_mut();
        }
        for (i, e) in edges.iter().enumerate() {
            py::PyTuple_SET_ITEM(ret, i as isize, py::Py_NewRef(e.tgt));
        }
        ret
    })
}
check_sig!(ng_subscript: Method);

/// mp_ass_subscript: replace the target(s) of `v` without changing the
/// number of edges.
#[cfg_attr(ported = "ng_ass_sub", no_mangle)]
pub unsafe extern "C" fn ng_ass_sub(ng: *mut NyNodeGraphObject, v: *mut PyObject, w: *mut PyObject) -> c_int {
    ffi_guard(|| unsafe {
        if w.is_null() {
            py::PyErr_SetString(py::PyExc_NotImplementedError, c"Item deletion is not implemented for nodegraphs.".as_ptr());
            return -1;
        }
        const CANT_RESIZE: &std::ffi::CStr = c"ng_ass_sub: can not change number of edges (wants to always be fast);\nconsider using .add_edge() etc. instead.";
        ng_maybesortetc(ng);
        let mut lo: *mut NyNodeGraphEdge = null_mut();
        let mut hi: *mut NyNodeGraphEdge = null_mut();
        if NyNodeGraph_Region(ng, v, &mut lo, &mut hi) == -1 {
            return -1;
        }
        let n = if lo.is_null() { 0 } else { hi.offset_from(lo) as usize };
        let edges: &mut [NyNodeGraphEdge] = if n == 0 { &mut [] } else { std::slice::from_raw_parts_mut(lo, n) };
        // Old targets are released only after the graph is consistent again.
        let mut garbage: Vec<*mut PyObject> = Vec::with_capacity(n);
        let r = if (*ng).is_mapping != 0 {
            if n != 1 {
                py::PyErr_SetString(py::PyExc_ValueError, CANT_RESIZE.as_ptr());
                -1
            } else {
                garbage.push(std::mem::replace(&mut edges[0].tgt, py::Py_NewRef(w)));
                0
            }
        } else if py::PyTuple_Check(w) == 0 {
            py::PyErr_SetString(py::PyExc_TypeError, c"ng_ass_sub: value to assign must be a tuple".as_ptr());
            -1
        } else if py::PyTuple_GET_SIZE(w) as usize != n {
            py::PyErr_SetString(py::PyExc_ValueError, CANT_RESIZE.as_ptr());
            -1
        } else {
            for (i, e) in edges.iter_mut().enumerate() {
                garbage.push(std::mem::replace(&mut e.tgt, py::Py_NewRef(py::PyTuple_GET_ITEM(w, i as isize))));
            }
            0
        };
        for g in garbage {
            py::Py_XDECREF(g);
        }
        r
    })
}
check_sig!(ng_ass_sub: unsafe extern "C" fn(*mut NyNodeGraphObject, *mut PyObject, *mut PyObject) -> c_int);
