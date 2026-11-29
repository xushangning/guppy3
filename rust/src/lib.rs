//! Rust port of `guppy.heapy.heapyc` (CPython 3.14, GIL build).
//!
//! The original C (src/heapy) is kept unmodified as a reference and is not
//! compiled. The only C linked in is bindgen's wrappers for CPython's
//! `static inline` helpers.
// Many items still carry their C names; they go away as the code moves to pyo3.
#![allow(non_snake_case, non_upper_case_globals)]
#![feature(thread_local)]

pub mod ffi;
mod guard;
#[macro_use]
mod macros;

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

/// Module init (multi-phase); heapyc_def is defined in data.rs.
#[no_mangle]
pub unsafe extern "C" fn PyInit_heapyc() -> *mut pyo3_ffi::PyObject {
    pyo3_ffi::PyModuleDef_Init((&raw mut crate::data::heapyc_def).cast())
}
