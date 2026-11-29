//! Rust port of `guppy.heapy.heapyc`, done top-down: Python-visible entry
//! points are moved here first, the C they call follows in later steps.
//! Functions keep their C names and signatures (`#[no_mangle] extern "C"`),
//! so the C that is not yet ported links to them unchanged.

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

extern "C" {
    /// The module init still lives in C (src/heapy/heapyc.c).
    fn PyInit_heapyc_c() -> *mut pyo3_ffi::PyObject;
}

/// Defined in Rust because a cdylib exports only Rust symbols.
#[no_mangle]
pub unsafe extern "C" fn PyInit_heapyc() -> *mut pyo3_ffi::PyObject {
    PyInit_heapyc_c()
}
