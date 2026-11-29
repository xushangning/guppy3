//! Iterating and materializing arbitrary iterables (src/heapy/heapyc.c).

use pyo3::ffi as py;
use pyo3::prelude::*;
use pyo3::types::{PyList, PyTuple};

use crate::sets::{is_immnodeset, is_mutnodeset, is_nodeset, NodeSet};
use crate::heapview::HeapView;
use crate::visit::Flow;

/// Call `f` for each item of `v` (node set, heap view, list or any
/// iterable) until it breaks. Returns whether it ran to the end.
pub fn for_each_item<'py>(v: &Bound<'py, PyAny>, mut f: impl FnMut(Borrowed<'_, 'py, PyAny>) -> Flow) -> PyResult<bool> {
    if let Some(ns) = NodeSet::of(v) {
        return ns.for_each(f);
    }
    if let Ok(hv) = v.cast::<HeapView>() {
        return HeapView::iterate(hv, f);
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
