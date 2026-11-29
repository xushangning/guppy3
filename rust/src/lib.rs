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
// The exact C docstring (trailing newline); `///` would not preserve it.
#[doc = "This module contains low level functionality for the heapy system.\nIt is intended to be wrapped in higher level library classes.\n\nSummary of module content.\n\nClasses\n    HeapView        Gives a parameterized view of the heap.\n    Horizon         Limits the view back to some moment in time.\n    NodeGraph           Graph of nodes (address-treated objects).\n    ObjectClassifier    Classifies objects on various criteria.\n    RootStateType       Root of heap traversal using Python internals.\n\nFunctions\n    has_deferred_refcount   Returns whether objects uses deferred\n                            refcount (freethreading-only).\n    interpreter         Start a new interpreter.\n    set_async_exc       Raise an exception in another thread.\n    xmemstats           Print system-dependent memory statistics.\n\nObject\n    RootState           The single instance of RootStateType.\n"]
fn heapyc(m: &pyo3::Bound<'_, pyo3::types::PyModule>) -> pyo3::PyResult<()> {
    module::init(m)
}
