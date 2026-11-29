//! Rust port of `guppy.heapy.heapyc` (CPython 3.14, GIL build).
//!
//! The original C (src/heapy) is kept unmodified as a reference and is not
//! compiled. The only C linked in is bindgen's wrappers for CPython's
//! `static inline` helpers.
// Many items still carry their C names; they go away as the code moves to pyo3.
#![allow(non_snake_case, non_upper_case_globals)]
#![feature(thread_local)]

pub mod ffi;
mod gil;
mod guard;
#[macro_use]
mod macros;

#[macro_use]
mod util;
mod iterate;
mod sets;
mod visit;
mod stw;
mod xt;
mod internals;
mod tables;
mod data;
mod stdtypes;

mod hv;
#[macro_use]
mod hv_cli;
mod classifier;
mod cli_and;
mod cli_dictof;
mod cli_findex;
mod cli_prod;
mod cli_rcs;
mod cli_user;
mod horizon;
mod module;
mod nodegraph;
mod relation;
mod rootstate;

#[pyo3::pymodule(gil_used = true)]
#[doc = "This module contains low level functionality for the heapy system.\nIt is intended to be wrapped in higher level library classes.\n\nSummary of module content.\n\nClasses\n    HeapView        Gives a parameterized view of the heap.\n    Horizon         Limits the view back to some moment in time.\n    NodeGraph           Graph of nodes (address-treated objects).\n    ObjectClassifier    Classifies objects on various criteria.\n    RootStateType       Root of heap traversal using Python internals.\n\nFunctions\n    has_deferred_refcount   Returns whether objects uses deferred\n                            refcount (freethreading-only).\n    interpreter         Start a new interpreter.\n    set_async_exc       Raise an exception in another thread.\n    xmemstats           Print system-dependent memory statistics.\n\nObject\n    RootState           The single instance of RootStateType.\n"]
fn heapyc(m: &pyo3::Bound<'_, pyo3::types::PyModule>) -> pyo3::PyResult<()> {
    module::init(m)
}
