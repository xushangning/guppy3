//! bindgen output for rust/wrapper.h: CPython 3.14 internals and the C parts
//! of heapyc. Core object types (`PyObject`, `PyTypeObject`, ...) come from
//! pyo3-ffi so the crate has a single definition of each.
#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    dead_code,
    improper_ctypes,
    clippy::all
)]

include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
