//! NodeGraph: a graph of edges between objects, compared by address
//! (src/heapy/nodegraph.c).

use std::ffi::c_int;
use std::mem::size_of;
use std::ops::ControlFlow;

use pyo3::exceptions::{PyKeyError, PyNotImplementedError, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::ffi as py;
use pyo3::ffi::PyObject;
use pyo3::prelude::*;
use pyo3::types::{PyList, PyTuple, PyType};
use pyo3::{PyTraverseError, PyVisit};

use crate::ffi::{NyHeapRelate, NyHeapTraverse, NyNodeGraphEdge, NyNodeGraphObject, PyGC_Head, NYHR_INTERATTR};
use crate::gil::GilCell;
use crate::iterate::{for_each_item, materialize_ordered};
use crate::sets::NodeSet;
use crate::visit::CONTINUE;

/// An edge. `repr(C)` with the layout of the C `NyNodeGraphEdge`, which
/// code not yet converted still reads through [`region`].
#[repr(C)]
pub struct Edge {
    pub src: Py<PyAny>,
    pub tgt: Py<PyAny>,
}
const _: () = assert!(size_of::<Edge>() == size_of::<NyNodeGraphEdge>());

impl Edge {
    fn key(&self) -> (usize, usize) {
        (self.src.as_ptr() as usize, self.tgt.as_ptr() as usize)
    }
}

struct Edges {
    list: Vec<Edge>,
    sorted: bool,
}

#[pyclass(module = "guppy.heapy.heapyc", name = "NodeGraph", subclass, frozen, mapping, immutable_type)]
#[doc = "NodeGraph([iterable [,is_mapping]])\n\nConstruct a new NodeGraph object. The arguments are:\n\n    iterable         An iterable object that will be used to\n                     initialize the new nodegraph. It should yield a\n                     sequence of edges of the form (source, target).\n\n    is_mapping       A boolean which, if True, will cause the nodegraph\n                     to be treated like a 'mapping'. It will then, for the\n                     purpose of indexing, be expected to contain a single\n                     target for each source node.\n\nA NodeGraph object contains pairs of nodes (edges) and can be indexed\non the first node of the pair (the source of an edge) to find all\nsecond nodes of such pairs (the targets of those edges).\n\nNodeGraph objects are used internally in the heapy system, for example\nto record dict ownership and shortest-path graphs.\n\nThey may be used generally for mapping and dict-like purposes, but\ndiffer in the following:\n\no The mapping is based on object identity - no equality or hashing is\n  assumed, so any object can be used as a key. Only the address is used.\n  To distinguish this usage from that of ordinary dicts and sets, such\n  objects are called 'nodes'.\n\no There may be any number of targets associated with each source.\n\no Performance characteristics differ from dicts, in somewhat subtle ways.\n"]
pub struct NodeGraph {
    edges: GilCell<Edges>,
    hiding_tag: GilCell<Option<Py<PyAny>>>,
    is_mapping: bool,
}

impl NodeGraph {
    fn with_mapping(is_mapping: bool) -> Self {
        NodeGraph {
            edges: GilCell::new(Edges { list: Vec::new(), sorted: false }),
            hiding_tag: GilCell::new(None),
            is_mapping,
        }
    }

    /// A new empty, non-mapping NodeGraph.
    pub fn new_empty(py: Python<'_>) -> PyResult<Bound<'_, NodeGraph>> {
        Bound::new(py, Self::with_mapping(false))
    }

    /// An empty graph of the same type and behaviour (hiding tag, flags).
    /// Made by NodeGraph's own `__new__`, so a subclass's `__new__` and
    /// `__init__` are not run.
    pub fn sibling<'py>(slf: &Bound<'py, NodeGraph>) -> PyResult<Bound<'py, NodeGraph>> {
        let py = slf.py();
        let ty: Bound<'py, PyType> = slf.get_type();
        let new = py.get_type::<NodeGraph>().getattr("__new__")?;
        let ng = new.call1((ty, py.None(), slf.get().is_mapping))?.cast_into::<NodeGraph>()?;
        ng.get().hiding_tag.set(py, slf.get().hiding_tag.get_ref(py));
        Ok(ng)
    }

    pub fn hiding_tag(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        self.hiding_tag.get_ref(py)
    }

    pub fn is_mapping(&self) -> bool {
        self.is_mapping
    }

    /// Add an edge. A repeat of the last edge is skipped.
    pub fn add_edge(&self, py: Python<'_>, src: &Bound<'_, PyAny>, tgt: &Bound<'_, PyAny>) {
        let mut e = self.edges.borrow_mut(py);
        if let Some(last) = e.list.last() {
            if last.src.is(src) && last.tgt.is(tgt) {
                return;
            }
        }
        e.list.push(Edge { src: src.clone().unbind(), tgt: tgt.clone().unbind() });
        e.sorted = false;
    }

    /// Sort by (src, tgt) address and drop duplicate edges (ng_sortetc).
    fn sort(&self, py: Python<'_>) {
        let garbage = {
            let mut e = self.edges.borrow_mut(py);
            if e.sorted {
                return;
            }
            e.list.sort_unstable_by_key(Edge::key);
            let mut garbage = Vec::new();
            let mut kept: Vec<Edge> = Vec::with_capacity(e.list.len());
            for edge in e.list.drain(..) {
                if kept.last().is_some_and(|l| l.key() == edge.key()) {
                    garbage.push(edge);
                } else {
                    kept.push(edge);
                }
            }
            kept.shrink_to_fit();
            e.list = kept;
            e.sorted = true;
            garbage
        };
        drop(garbage); // after the borrow: a decref may run code
    }

    /// Run `f` on the edges with source `key` (binary search after sorting).
    /// `f` must not call Python code or release references.
    pub fn with_region<R>(&self, py: Python<'_>, key: *mut PyObject, f: impl FnOnce(&[Edge]) -> R) -> R {
        self.sort(py);
        let e = self.edges.borrow(py);
        let k = key as usize;
        let lo = e.list.partition_point(|x| (x.src.as_ptr() as usize) < k);
        let hi = lo + e.list[lo..].partition_point(|x| x.src.as_ptr() as usize == k);
        f(&e.list[lo..hi])
    }

    /// The targets of the edges with source `key`.
    pub fn targets<'py>(&self, py: Python<'py>, key: &Bound<'py, PyAny>) -> Vec<Bound<'py, PyAny>> {
        self.with_region(py, key.as_ptr(), |es| es.iter().map(|e| e.tgt.bind(py).clone()).collect())
    }

    /// Remove all edges.
    pub fn clear_edges(&self, py: Python<'_>) {
        let old = std::mem::take(&mut self.edges.borrow_mut(py).list);
        drop(old);
    }

    /// Exchange the contents of two graphs with the same behaviour.
    pub fn swap(&self, py: Python<'_>, other: &NodeGraph) -> PyResult<()> {
        if self.is_mapping != other.is_mapping {
            return Err(PyValueError::new_err("swap: nodegraphs have different behavior"));
        }
        if std::ptr::eq(self, other) {
            return Ok(());
        }
        std::mem::swap(&mut *self.edges.borrow_mut(py), &mut *other.edges.borrow_mut(py));
        std::mem::swap(&mut *self.hiding_tag.borrow_mut(py), &mut *other.hiding_tag.borrow_mut(py));
        Ok(())
    }

    /// Add the edges of `u`, an iterable of (src, tgt) pairs (e.g. a NodeGraph).
    pub fn update_from(&self, u: &Bound<'_, PyAny>) -> PyResult<()> {
        let py = u.py();
        let mat = materialize_ordered(u)?;
        for_each_item(&mat, |item| {
            let pair = match item.cast::<PyTuple>() {
                Ok(t) if t.len() == 2 => t,
                _ => return Err(PyTypeError::new_err("update: right argument must be sequence of 2-tuples")),
            };
            self.add_edge(py, &pair.get_item(0)?, &pair.get_item(1)?);
            CONTINUE
        })?;
        Ok(())
    }

    fn snapshot<'py>(&self, py: Python<'py>) -> Vec<(Bound<'py, PyAny>, Bound<'py, PyAny>)> {
        self.edges.borrow(py).list.iter().map(|e| (e.src.bind(py).clone(), e.tgt.bind(py).clone())).collect()
    }

    fn edge_ends<'py>(&self, py: Python<'py>, src: bool) -> PyResult<NodeSet<'py>> {
        let tag = self.hiding_tag(py).map(|t| t.into_bound(py));
        let ns = NodeSet::new_hiding(py, tag.as_ref())?;
        for (s, t) in self.snapshot(py) {
            ns.insert(if src { &s } else { &t })?;
        }
        Ok(ns)
    }

    fn copy_of<'py>(slf: &Bound<'py, NodeGraph>) -> PyResult<Bound<'py, NodeGraph>> {
        let cp = Self::sibling(slf)?;
        cp.get().update_from(slf.as_any())?;
        Ok(cp)
    }

    fn invert_edges(&self, py: Python<'_>) {
        let mut e = self.edges.borrow_mut(py);
        for edge in e.list.iter_mut() {
            std::mem::swap(&mut edge.src, &mut edge.tgt);
        }
        e.sorted = false;
    }
}

#[pymethods]
impl NodeGraph {
    #[new]
    #[pyo3(signature = (iterable = None, is_mapping = None), text_signature = None)]
    fn py_new(iterable: Option<&Bound<'_, PyAny>>, is_mapping: Option<&Bound<'_, PyAny>>) -> PyResult<Self> {
        let is_mapping = match is_mapping {
            Some(m) => m.is_truthy()?,
            None => false,
        };
        let ng = Self::with_mapping(is_mapping);
        if let Some(it) = iterable.filter(|it| !it.is_none()) {
            ng.update_from(it)?;
        }
        Ok(ng)
    }

    #[getter(_hiding_tag_)]
    #[doc = "The hiding tag: if it is the the same object as the hiding tag\nof a HeapView object, the nodegraph will be hidden from that view."]
    fn get_hiding_tag(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.hiding_tag(py).ok_or_else(|| pyo3::exceptions::PyAttributeError::new_err("_hiding_tag_"))
    }

    #[setter(_hiding_tag_)]
    fn set_hiding_tag(&self, py: Python<'_>, value: Py<PyAny>) {
        self.hiding_tag.set(py, Some(value));
    }

    #[deleter(_hiding_tag_)]
    fn del_hiding_tag(&self, py: Python<'_>) {
        self.hiding_tag.set(py, None);
    }

    #[getter(is_mapping)]
    #[doc = "NG.is_mapping : boolean kind, read only\n\nTrue if NG is a 'mapping'. Then, only one edge is allowed for each\nsource; indexing returns the actual target object instead of a tuple\nof targets."]
    fn get_is_mapping(&self) -> u8 {
        self.is_mapping.into()
    }

    #[getter(is_sorted)]
    #[doc = "NG.is_sorted : boolean kind, read only\n\nTrue if NG is sorted. It will become unsorted after any update. It\nwill need to be sorted to make it possible to find edges\n(implementation uses binary search). Any indexing operation will\nautomatically sort it if it was not already sorted.  The flag is\ncurrently used from Python to see if the nodegraph has been used at\nleast once after update, so that it will not be cleared too early."]
    fn get_is_sorted(&self, py: Python<'_>) -> u8 {
        self.edges.borrow(py).sorted.into()
    }

    #[pyo3(name = "add_edge", signature = (source, target, /), text_signature = None)]
    #[doc = "NG.add_edge(source, target)\n\nAdd to NG, an edge from source to target."]
    fn py_add_edge(&self, py: Python<'_>, source: &Bound<'_, PyAny>, target: &Bound<'_, PyAny>) {
        self.add_edge(py, source, target)
    }

    #[pyo3(signature = (srcs, tgt, /), text_signature = None)]
    #[doc = "NG.add_edges_n1(srcs:iterable, tgt)\n\nAdd to NG, for each src in srcs, an edge from src to tgt."]
    fn add_edges_n1(&self, srcs: &Bound<'_, PyAny>, tgt: &Bound<'_, PyAny>) -> PyResult<()> {
        let py = srcs.py();
        let mat = materialize_ordered(srcs)?;
        for_each_item(&mat, |src| {
            self.add_edge(py, &src, tgt);
            CONTINUE
        })?;
        Ok(())
    }

    #[pyo3(text_signature = "($self, /)")]
    #[doc = "NG.as_flat_list() -> list\n\nReturn the edges of NG in the form [src0, tgt0, src1, tgt1 ...]."]
    fn as_flat_list<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        PyList::new(py, self.snapshot(py).into_iter().flat_map(|(s, t)| [s, t]))
    }

    #[pyo3(text_signature = "($self, /)")]
    #[doc = "NG.clear()\n\nRemove all items from NG."]
    fn clear(&self, py: Python<'_>) {
        self.clear_edges(py)
    }

    #[pyo3(text_signature = "($self, /)")]
    #[doc = "NG.copy() -> NodeGraph\n\nReturn a copy of NG."]
    fn copy<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, NodeGraph>> {
        Self::copy_of(slf)
    }

    #[pyo3(signature = (object, /), text_signature = "($self, object, /)")]
    #[doc = "NG.domain_covers(X:iterable) -> bool\n\nReturn True if each node in X is the source of some edge in NG, False otherwise."]
    fn domain_covers(&self, object: &Bound<'_, PyAny>) -> PyResult<bool> {
        let py = object.py();
        let mat = materialize_ordered(object)?;
        for_each_item(&mat, |x| {
            Ok(if self.with_region(py, x.as_ptr(), |es| es.is_empty()) { ControlFlow::Break(()) } else { ControlFlow::Continue(()) })
        })
    }

    #[pyo3(signature = (object, /), text_signature = "($self, object, /)")]
    #[doc = "NG.domain_restricted(X:iterable) -> NodeGraph\n\nReturn a new NodeGraph, containing those edges in NG that have source in X."]
    fn domain_restricted<'py>(slf: &Bound<'py, Self>, object: &Bound<'py, PyAny>) -> PyResult<Bound<'py, NodeGraph>> {
        let py = slf.py();
        let ret = Self::sibling(slf)?;
        let mat = materialize_ordered(object)?;
        for_each_item(&mat, |x| {
            for tgt in slf.get().targets(py, &x) {
                ret.get().add_edge(py, &x, &tgt);
            }
            CONTINUE
        })?;
        Ok(ret)
    }

    #[pyo3(text_signature = "($self, /)")]
    #[doc = "NG.get_domain() -> NodeSet\n\nReturn the set of nodes that are the source of some edge in NG."]
    fn get_domain<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        Ok(self.edge_ends(py, true)?.into_any())
    }

    #[pyo3(text_signature = "($self, /)")]
    #[doc = "NG.get_range() -> NodeSet\n\nReturn the set of nodes that are the target of some edge in NG."]
    fn get_range<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        Ok(self.edge_ends(py, false)?.into_any())
    }

    #[pyo3(text_signature = "($self, /)")]
    #[doc = "NG.invert()\n\nInvert the edges of NG."]
    fn invert(&self, py: Python<'_>) {
        self.invert_edges(py)
    }

    #[pyo3(text_signature = "($self, /)")]
    #[doc = "NG.inverted() -> NodeGraph\n\nReturn a copy of NG with the edges inverted."]
    fn inverted<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, NodeGraph>> {
        let cp = Self::copy_of(slf)?;
        cp.get().invert_edges(slf.py());
        Ok(cp)
    }

    #[pyo3(signature = (object, /), text_signature = "($self, object, /)")]
    #[doc = "NG.relimg(X:iterable) -> NodeSet\n\nReturn the relational image of NG wrt X. That is, the set of nodes\nthat are the target of some edge that have its source in X."]
    fn relimg<'py>(&self, object: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = object.py();
        let mat = materialize_ordered(object)?;
        let tag = self.hiding_tag(py).map(|t| t.into_bound(py));
        let ns = NodeSet::new_hiding(py, tag.as_ref())?;
        for_each_item(&mat, |x| {
            for tgt in self.targets(py, &x) {
                ns.insert(&tgt)?;
            }
            CONTINUE
        })?;
        Ok(ns.into_any())
    }

    #[pyo3(signature = (object, /), text_signature = "($self, object, /)")]
    #[doc = "NG.update(X:iterable)\n\nUpdate NG with the edges from X,\nspecified as pairs of the form (source, target)."]
    fn update(&self, object: &Bound<'_, PyAny>) -> PyResult<()> {
        self.update_from(object)
    }

    #[pyo3(signature = (object, /), text_signature = "($self, object, /)")]
    #[doc = "NG.updated(X:iterable) -> NodeGraph\n\nReturn a copy of NG updated with the edges from X,\nspecified as pairs of the form (source, target)."]
    fn updated<'py>(slf: &Bound<'py, Self>, object: &Bound<'py, PyAny>) -> PyResult<Bound<'py, NodeGraph>> {
        let cp = Self::copy_of(slf)?;
        cp.get().update_from(object)?;
        Ok(cp)
    }

    fn __len__(&self, py: Python<'_>) -> usize {
        self.sort(py);
        self.edges.borrow(py).list.len()
    }

    /// The target (mapping) or tuple of targets of `key`.
    fn __getitem__<'py>(&self, key: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = key.py();
        let mut tgts = self.targets(py, key);
        if self.is_mapping {
            return match tgts.len() {
                0 => Err(PyKeyError::new_err(key.clone().unbind())),
                1 => Ok(tgts.pop().expect("one target")),
                _ => Err(PyValueError::new_err("Ambiguos mapping")),
            };
        }
        Ok(PyTuple::new(py, tgts)?.into_any())
    }

    /// Replace the target(s) of `key` without changing the number of edges.
    fn __setitem__(&self, key: &Bound<'_, PyAny>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        const CANT_RESIZE: &str = "ng_ass_sub: can not change number of edges (wants to always be fast);\nconsider using .add_edge() etc. instead.";
        let py = key.py();
        let new: Vec<Py<PyAny>> = if self.is_mapping {
            vec![value.clone().unbind()]
        } else {
            let t = value.cast::<PyTuple>().map_err(|_| PyTypeError::new_err("ng_ass_sub: value to assign must be a tuple"))?;
            t.iter().map(Bound::unbind).collect()
        };
        self.sort(py);
        let garbage = {
            let mut e = self.edges.borrow_mut(py);
            let k = key.as_ptr() as usize;
            let lo = e.list.partition_point(|x| (x.src.as_ptr() as usize) < k);
            let hi = lo + e.list[lo..].partition_point(|x| x.src.as_ptr() as usize == k);
            if hi - lo != new.len() {
                return Err(PyValueError::new_err(CANT_RESIZE));
            }
            // Old targets are released only after the borrow ends.
            e.list[lo..hi].iter_mut().zip(new).map(|(edge, t)| std::mem::replace(&mut edge.tgt, t)).collect::<Vec<_>>()
        };
        drop(garbage);
        Ok(())
    }

    fn __delitem__(&self, _key: &Bound<'_, PyAny>) -> PyResult<()> {
        Err(PyNotImplementedError::new_err("Item deletion is not implemented for nodegraphs."))
    }

    /// Iterator over the (sorted) edges as (src, tgt) tuples.
    fn __iter__(slf: &Bound<'_, Self>) -> NodeGraphIter {
        let py = slf.py();
        slf.get().sort(py);
        let oldsize = slf.get().edges.borrow(py).list.len();
        NodeGraphIter { ng: slf.clone().unbind(), pos: GilCell::new(0), oldsize }
    }

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        // SAFETY: tp_traverse runs with the GIL held.
        let py = unsafe { Python::assume_attached() };
        if let Some(e) = self.edges.try_borrow(py) {
            for edge in &e.list {
                visit.call(&edge.src)?;
                visit.call(&edge.tgt)?;
            }
        }
        if let Some(tag) = self.hiding_tag.try_borrow(py) {
            visit.call(&*tag)?;
        }
        Ok(())
    }

    fn __clear__(&self) {
        // SAFETY: tp_clear runs with the GIL held.
        let py = unsafe { Python::assume_attached() };
        self.hiding_tag.set(py, None);
        self.clear_edges(py);
    }
}

#[pyclass(module = "guppy.heapy.heapyc", name = "nodegraph_iterator", frozen, immutable_type)]
pub struct NodeGraphIter {
    ng: Py<NodeGraph>,
    pos: GilCell<usize>,
    oldsize: usize,
}

#[pymethods]
impl NodeGraphIter {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyTuple>>> {
        let ng = self.ng.get();
        let edges = ng.edges.borrow(py);
        let mut pos = self.pos.borrow_mut(py);
        if *pos >= edges.list.len() {
            return Ok(None);
        }
        if edges.list.len() != self.oldsize || !edges.sorted {
            return Err(PyRuntimeError::new_err("nodegraph changed size during iteration"));
        }
        let e = &edges.list[*pos];
        *pos += 1;
        let (s, t) = (e.src.bind(py).clone(), e.tgt.bind(py).clone());
        drop(edges);
        Ok(Some(PyTuple::new(py, [s, t])?))
    }

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.ng)
    }
}

// ---- heapdef hooks: how HeapView sizes, traverses and relates NodeGraphs ---

/// The NodeGraph a heapdef hook was called with.
///
/// # Safety
/// `obj` must be a live NodeGraph (the heapdef is registered for its type).
unsafe fn ng_of<'a>(obj: *mut PyObject) -> &'a NodeGraph {
    // SAFETY: per the contract; frozen pyclasses give out shared references.
    unsafe {
        let py = Python::assume_attached();
        let b = Borrowed::from_ptr(py, obj).cast_unchecked::<NodeGraph>();
        &*(b.get() as *const NodeGraph)
    }
}

pub unsafe extern "C" fn nodegraph_size(obj: *mut PyObject) -> usize {
    crate::guard::ffi_guard(|| unsafe {
        let py = Python::assume_attached();
        let ng = ng_of(obj);
        let mut z = (*py::Py_TYPE(obj)).tp_basicsize as usize + ng.edges.borrow(py).list.capacity() * size_of::<Edge>();
        if py::PyObject_IS_GC(obj) != 0 {
            z += size_of::<PyGC_Head>();
        }
        z
    })
}

pub unsafe extern "C" fn nodegraph_traverse(t: *mut NyHeapTraverse) -> c_int {
    crate::guard::ffi_guard(|| unsafe {
        let t = &*t;
        let py = Python::assume_attached();
        let tag = ng_of(t.obj).hiding_tag.borrow(py).as_ref().map_or(std::ptr::null_mut(), |o| o.as_ptr());
        if t._hiding_tag_ != tag {
            let trav = (*py::Py_TYPE(t.obj)).tp_traverse.expect("NodeGraph without tp_traverse");
            return trav(t.obj, crate::util::visitproc_of(t.visit), t.arg);
        }
        0
    })
}

pub unsafe extern "C" fn nodegraph_relate(r: *mut NyHeapRelate) -> c_int {
    crate::guard::ffi_guard(|| unsafe {
        let py = Python::assume_attached();
        let rr = &*r;
        let visit = rr.visit.expect("NULL relate visit");
        let names: Vec<String> = {
            let e = ng_of(rr.src).edges.borrow(py);
            let mut names = Vec::new();
            for (i, edge) in e.list.iter().enumerate() {
                if rr.tgt == edge.src.as_ptr() {
                    names.push(format!("edges[{i}].src"));
                }
                if rr.tgt == edge.tgt.as_ptr() {
                    names.push(format!("edges[{i}].tgt"));
                }
            }
            names
        };
        for name in names {
            if visit(NYHR_INTERATTR, crate::util::py_str(&name), r) != 0 {
                return 0;
            }
        }
        0
    })
}

// ---- raw interface for code not yet converted --------------------------------

/// The NodeGraph behind a pointer held by unconverted code.
///
/// # Safety
/// `ng` must point to a live NodeGraph.
pub unsafe fn raw<'a>(ng: *mut NyNodeGraphObject) -> &'a NodeGraph {
    unsafe { ng_of(ng.cast()) }
}

pub unsafe fn NyNodeGraph_New(_ms: *mut crate::ffi::HeapycState) -> *mut NyNodeGraphObject {
    let py = unsafe { Python::assume_attached() };
    match NodeGraph::new_empty(py) {
        Ok(ng) => ng.into_ptr().cast(),
        Err(e) => {
            e.restore(py);
            std::ptr::null_mut()
        }
    }
}

pub unsafe fn NyNodeGraph_AddEdge(ng: *mut NyNodeGraphObject, src: *mut PyObject, tgt: *mut PyObject) -> c_int {
    unsafe {
        let py = Python::assume_attached();
        raw(ng).add_edge(py, &Borrowed::from_ptr(py, src), &Borrowed::from_ptr(py, tgt));
    }
    0
}

pub unsafe fn NyNodeGraph_Clear(ng: *mut NyNodeGraphObject) {
    unsafe { raw(ng).clear_edges(Python::assume_attached()) }
}

pub unsafe fn NyNodeGraph_SiblingNew(ng: *mut NyNodeGraphObject) -> *mut NyNodeGraphObject {
    unsafe {
        let py = Python::assume_attached();
        let b = Borrowed::from_ptr(py, ng.cast()).cast_unchecked::<NodeGraph>();
        match NodeGraph::sibling(&b) {
            Ok(s) => s.into_ptr().cast(),
            Err(e) => {
                e.restore(py);
                std::ptr::null_mut()
            }
        }
    }
}

pub unsafe fn NyNodeGraph_Swap(a: *mut NyNodeGraphObject, b: *mut NyNodeGraphObject) -> c_int {
    unsafe {
        let py = Python::assume_attached();
        match raw(a).swap(py, raw(b)) {
            Ok(()) => 0,
            Err(e) => {
                e.restore(py);
                -1
            }
        }
    }
}

/// Edges with source `key`, as a slice into the sorted edge list (same
/// layout as `NyNodeGraphEdge`). The slice is valid until the graph changes.
pub(crate) unsafe fn region<'a>(ng: *mut NyNodeGraphObject, key: *mut PyObject) -> Option<&'a [NyNodeGraphEdge]> {
    unsafe {
        let py = Python::assume_attached();
        Some(raw(ng).with_region(py, key, |es| std::slice::from_raw_parts(es.as_ptr().cast::<NyNodeGraphEdge>(), es.len())))
    }
}

pub unsafe fn NyNodeGraph_Region(
    ng: *mut NyNodeGraphObject,
    key: *mut PyObject,
    lop: *mut *mut NyNodeGraphEdge,
    hip: *mut *mut NyNodeGraphEdge,
) -> c_int {
    unsafe {
        let es = region(ng, key).unwrap_or(&[]);
        *lop = es.as_ptr().cast_mut();
        *hip = es.as_ptr().add(es.len()).cast_mut();
    }
    0
}
