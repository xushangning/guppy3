//! Build script for the Rust port of heapyc.
//!
//! 1. Run bindgen over `wrapper.h` (CPython 3.14 internal headers + guppy's
//!    own headers) to get Rust declarations of the C structs and functions.
//!    `wrap_static_fns` turns `static inline` helpers into linkable wrappers.
//! 2. Compile bindgen's wrappers into a static library linked into the
//!    extension.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The target Python's include directory and sys.hexversion (PY_VERSION_HEX,
/// which bindgen cannot evaluate from the headers).
fn python_info() -> (String, u64) {
    let python = env::var("PYO3_PYTHON")
        .or_else(|_| env::var("PYTHON_SYS_EXECUTABLE"))
        .unwrap_or_else(|_| "python3".to_string());
    let out = Command::new(&python)
        .args(["-c", "import sys, sysconfig; print(sysconfig.get_paths()['include']); print(sys.hexversion); print(sysconfig.get_config_var('Py_GIL_DISABLED') or 0)"])
        .output()
        .unwrap_or_else(|e| panic!("could not run {python}: {e}"));
    assert!(out.status.success(), "{python} failed to report its include dir");
    let text = String::from_utf8(out.stdout).unwrap();
    let mut lines = text.lines();
    let inc = lines.next().unwrap().trim().to_string();
    let hex = lines.next().unwrap().trim().parse().unwrap();
    let gil_disabled = lines.next().unwrap().trim() != "0";
    assert!(!gil_disabled, "heapyc supports only the GIL build of CPython");
    (inc, hex)
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let (inc, hexversion) = python_info();
    let inc_internal = Path::new(&inc).join("internal");

    // --- bindgen -----------------------------------------------------------
    let bindings = bindgen::Builder::default()
        .header(manifest.join("wrapper.h").to_str().unwrap())
        .clang_arg(format!("-I{inc}"))
        .clang_arg(format!("-I{}", inc_internal.display()))
        // guppy's own API: everything declared in its headers
        .allowlist_file(".*/(heapy|sets)/[a-z_]+\\.h")
        .allowlist_file(".*/include/guppy\\.h")
        // CPython internals heapy reads
        .allowlist_type("PyFunctionObject|PyTracebackObject|PyCellObject|PyCFunctionObject|PyHeapTypeObject|managed_static_type_state|_import_state|_PyLockFlags|_is|_ts|_PyInterpreterFrame|PyCodeObject|PyFrameObject|_PyRuntimeState|PyGC_Head")
        .allowlist_var("METH_.*|Py_tp_.*|Py_mp_.*|Py_T_.*|_Py_T_OBJECT|Py_READONLY|Py_TPFLAGS_.*|_PyRuntime|stderr|PyCell_Type|CO_FAST_.*|_Py_TPFLAGS_STATIC_BUILTIN|_Py_MAX_MANAGED_STATIC_.*")
        .allowlist_function(
            "PyStackRef_AsPyObjectBorrow|_PyLocals_GetKind|_PyGC_FINALIZED|_PyType_PreHeaderSize\
             |_PyObject_GetDictPtr|_PySys_GetSizeOf|PyMutex_LockFlags|_PyMutex_Unlock\
             |PyUnstable_Object_IsUniquelyReferenced|PyDict_SetDefaultRef|NY_ASSERT_IMMUTABLE_BUILTIN\
             |PyRefTracer_GetTracer|_PyMutex_Lock|gc_get_objects\
             |_PyTraceMalloc_GetTraceback|PyImport_ImportModuleAttrString|PyRefTracer_SetTracer\
             |_PyObject_GetManagedDict|PyUnicode_EqualToUTF8|_PySet_NextEntry\
             |_PyObject_New|_PyObject_GC_New|_PyObject_GC_NewVar",
        )
        // One set of core CPython object types: take them from pyo3-ffi.
        .blocklist_type("_object|PyObject|PyVarObject|_typeobject|PyTypeObject|Py_ssize_t|Py_hash_t")
        .raw_line("#[allow(unused_imports)] use pyo3::ffi::{PyObject, PyVarObject, PyTypeObject, Py_ssize_t, Py_hash_t};")
        .raw_line(format!("pub const PY_VERSION_HEX: ::std::os::raw::c_ulong = {hexversion:#x};"))
        .wrap_static_fns(true)
        .wrap_static_fns_path(out.join("static_wrappers"))
        .derive_default(false)
        .layout_tests(true)
        .generate()
        .expect("bindgen failed on rust/wrapper.h");
    bindings
        .write_to_file(out.join("bindings.rs"))
        .expect("could not write bindings.rs");

    // bindgen's wrappers for CPython's static inline functions. The generated
    // file includes wrapper.h itself.
    cc::Build::new()
        .include(&inc)
        .include(&inc_internal)
        .include(&manifest)
        .flag("-UNDEBUG")
        .warnings(false)
        .file(out.join("static_wrappers.c"))
        .compile("heapyc_static_wrappers");

    for dir in ["../src/heapy", "../src/include", "../src/sets", "wrapper.h"] {
        println!("cargo:rerun-if-changed={}", manifest.join(dir).display());
    }
    println!("cargo:rerun-if-env-changed=PYO3_PYTHON");

}
