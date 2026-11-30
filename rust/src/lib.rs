//! Rust port of `guppy.heapy.heapyc` (CPython 3.14, GIL build).
//!
//! The original C (src/heapy) is kept unmodified as a reference and is not
//! compiled. The only C linked in is bindgen's wrappers for CPython's
//! `static inline` helpers.
// The doc comments of Python-visible items are the C docstrings, in Python's
// notation ([optional args], <placeholders>, indented examples), not Markdown.
#![allow(rustdoc::broken_intra_doc_links, rustdoc::invalid_html_tags, rustdoc::bare_urls, rustdoc::invalid_rust_codeblocks)]

pub mod ffi;
mod gil;
mod guard;

#[macro_use]
mod util;
mod internals;
mod iterate;
mod sets;
mod stdtypes;
mod visit;

mod classifier;
mod heapview;
mod horizon;
mod module;
mod nodegraph;
mod nodetuple;
mod relation;
mod rootstate;

#[pyo3::pymodule(gil_used = true)]
/// This module contains low level functionality for the heapy system.
/// It is intended to be wrapped in higher level library classes.
///
/// Summary of module content.
///
/// Classes
///     HeapView        Gives a parameterized view of the heap.
///     Horizon         Limits the view back to some moment in time.
///     NodeGraph           Graph of nodes (address-treated objects).
///     ObjectClassifier    Classifies objects on various criteria.
///     RootStateType       Root of heap traversal using Python internals.
///
/// Functions
///     has_deferred_refcount   Returns whether objects uses deferred
///                             refcount (freethreading-only).
///     interpreter         Start a new interpreter.
///     set_async_exc       Raise an exception in another thread.
///     xmemstats           Print system-dependent memory statistics.
///
/// Object
///     RootState           The single instance of RootStateType.
fn heapyc(m: &pyo3::Bound<'_, pyo3::types::PyModule>) -> pyo3::PyResult<()> {
    module::init(m)
}
