//! Rust port of `guppy.heapy.heapyc` (CPython 3.14, GIL build).
//!
//! Every function and data definition of the extension is implemented here
//! under its C name and signature. The original C (src/heapy) is still
//! compiled as a reference: for each name in PORTED (build.rs) the C version
//! is renamed `<name>_c`, and removing a name switches that item back to C.
//! The only C linked in otherwise is bindgen's wrappers for CPython's
//! `static inline` helpers.
#![feature(thread_local)]

pub mod ffi;
mod guard;
#[macro_use]
mod macros;
#[macro_use]
mod sig;

#[macro_use]
mod util;
mod iterate;
mod sets;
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

/// Module init (multi-phase): heapyc_def is defined in data.rs (or, with it
/// removed from PORTED, in src/heapy/heapyc.c).
#[no_mangle]
pub unsafe extern "C" fn PyInit_heapyc() -> *mut pyo3_ffi::PyObject {
    pyo3_ffi::PyModuleDef_Init((&raw mut ffi::heapyc_def).cast())
}
