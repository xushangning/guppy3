//! Build script for the Rust port of heapyc.
//!
//! 1. Run bindgen over `wrapper.h` (CPython 3.14 internal headers + guppy's
//!    own headers) to get Rust declarations of the C structs and functions.
//!    `wrap_static_fns` turns `static inline` helpers into linkable wrappers.
//! 2. Compile the C files that have not been ported yet, plus bindgen's
//!    wrappers, into a static library linked into the extension.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

/// C files of heapyc. All of their functions and data are ported; they are
/// compiled as the reference versions selected by removing names from
/// PORTED (unused copies are dropped by the linker).
const C_SOURCES: &[&str] = &[
    "heapyc.c",
    "classifier.c",
    "horizon.c",
    "hv.c",
    "hv_cli.c",
    "hv_cli_and.c",
    "hv_cli_dictof.c",
    "hv_cli_findex.c",
    "hv_cli_id.c",
    "hv_cli_idset.c",
    "hv_cli_indisize.c",
    "hv_cli_prod.c",
    "hv_cli_rcs.c",
    "hv_cli_rel.c",
    "hv_cli_user.c",
    "impsets.c",
    "nodegraph.c",
    "rootstate.c",
    "stdtypes.c",
    "worklist.c",
    "xmemstats.c",
];

/// Functions implemented in Rust. For each one, Rust exports the C symbol
/// and the C definition (kept for comparison) is compiled as `<name>_c`.
/// Remove a name to switch that function back to its C version.
const PORTED: &[&str] = &[
    // tier 0
    "hv_new",
    "hv_register__hiding_tag__type",
    "hv_register_hidden_exact_type",
    "xt_he_traverse",
    "xt_no_traverse",
    "rootstate_getattr",
    "hv_cli_none",
    // tier 1
    "hv_heap",
    "hv_indisize_sum",
    "hv_relate",
    "hv_relimg",
    "hv_get_limitframe",
    "hv_set_limitframe",
    "hv_update_referrers",
    "ng_new",
    "ng_get_domain",
    "ng_get_range",
    "ng_relimg",
    "ng_domain_covers",
    "ng_clear_method",
    // tier 2
    "hv_cli_type",
    "hv_cli_id",
    "hv_cli_indisize",
    "hv_cli_and",
    "hv_cli_dictof",
    "nodetuple_hash",
    "nodetuple_richcompare",
    "cli_select",
    "cli_epartition",
    // tier 3
    "hv_numedges",
    "hv_reachable",
    "hv_reachable_x",
    "hv_shpathstep",
    "hv_update_referrers_completely",
    "horizon_new",
    "horizon_news",
    "rel_new",
    "rel_hash",
    "rel_richcompare",
    // tier 4
    "hv_cli_idset",
    "hv_cli_user_defined",
    "hv_cli_findex",
    "hv_cli_rcs",
    "hv_cli_prod",
    "hv_cli_inrel",
    "cli_classify",
    "cli_partition",
    "hv_delete_extra_type",
    "ng_add_edge",
    "ng_update",
    "ng_updated",
    "ng_copy",
    "ng_iter",
    "ng_invert",
    "ng_inverted",
    "ng_as_flat_list",
    "ng_domain_restricted",
    // tier 5 (entry points with tests added in Phase 0)
    "hv_update_dictowners",
    "rootstate_new",
    "rootstate_dir",
    "hp_has_deferred_refcount",
    "hp_xmemstats",
    // phase 3: worklist.c
    "NySTWWorkList_Push",
    "NySTWWorkList_Pop",
    "NySTWWorkList_Peek",
    "NySTWWorkList_ReplaceLast",
    // phase 3: impsets.c
    "NyMutNodeSet_New",
    "NyMutNodeSet_NewHiding",
    "NyMutNodeSet_NewFlags",
    "NyNodeSet_setobj",
    "NyNodeSet_clrobj",
    "NyNodeSet_hasobj",
    "NyNodeSet_iterate",
    "NyImmNodeSet_NewCopy",
    "NyImmNodeSet_NewSingleton",
    "NyNodeSet_be_immutable",
    "NySTWMutNodeSet_InitOnStack",
    "NySTWMutNodeSet_Destroy",
    "import_sets",
    // phase 3: heapyc.c utilities
    "iterable_iterate",
    "iterable_materialize",
    "iterable_materialize_ordered",
    "gc_get_objects",
    // phase 3: rest of nodegraph.c
    "ngiter_clear",
    "ngiter_dealloc",
    "ngiter_traverse",
    "ngiter_iternext",
    "NyNodeGraph_Clear",
    "ng_gc_clear",
    "ng_dealloc",
    "ng_gc_traverse",
    "NyNodeGraph_AddEdge",
    "ng_maybesortetc",
    "ng_add_edges_n1",
    "NyNodeGraph_SubtypeNew",
    "NyNodeGraph_SiblingNew",
    "NyNodeGraph_Copy",
    "NyNodeGraph_Invert",
    "NyNodeGraph_Inverted",
    "NyNodeGraph_Region",
    "NyNodeGraph_Swap",
    "NyNodeGraph_Update",
    "NyNodeGraph_New",
    "nodegraph_size",
    "nodegraph_traverse",
    "nodegraph_relate",
    "ng_length",
    "ng_subscript",
    "ng_ass_sub",
    // phase 3-4: classifier.c, Relation and NodeTuple slots
    "NyObjectClassifier_Compare",
    "cli_dealloc",
    "cli_traverse",
    "cli_clear",
    "cli_cmp_as_int",
    "NyObjectClassifier_New",
    "rel_dealloc",
    "NyRelation_SubTypeNew",
    "NyRelation_New",
    "rel_traverse",
    "rel_clear",
    "nodetuple_traverse",
    // phase 3-4: rest of horizon.c
    "horizon_tracer",
    "horizon_install",
    "horizon_dealloc",
    "horizon_update_trav",
    // phase 3: owner graph
    "hv_cli_dictof_update",
    // phase 3: HeapView traversal core (hv.c)
    "NY_ASSERT_IMMUTABLE_BUILTIN",
    "hv_gc_traverse",
    "hv_gc_clear",
    "hv_default_size",
    "xt_error_size",
    "xt_default_relate",
    "xt_hd_relate",
    "xt_inherited_relate",
    "xt_error_relate",
    "xt_error_traverse",
    "xt_tp_traverse",
    "xt_hd_traverse",
    "hv_extra_type",
    "xt_traverse",
    "hv_mutnodeset_new",
    "hv_std_size",
    "hv_std_relate",
    "hv_std_traverse",
    "hv_is_dict_hidden",
    "hv_is_obj_hidden",
    "hv_cleanup_mutset",
    "NyHeapView_SubTypeNew",
    "hv_dealloc",
    "NyHeapView_iterate",
    "hv_update_static_types",
    "hv_get_member_offset",
    // phase 3
    "hv_set_null_metatype_error",
    // phase 4: per-type relate/traverse (stdtypes.c)
    "dict_relate_kv",
    "dict_relate",
    "dict_traverse",
    "dictproxy_relate",
    "list_relate",
    "tuple_relate",
    "set_relate",
    "function_relate",
    "module_relate",
    "frame_relate",
    "frame_traverse",
    "traceback_relate",
    "cell_relate",
    "meth_relate",
    "code_traverse",
    "code_relate",
    "type_traverse",
    "type_relate",
    // phase 4: rootstate.c
    "rootstate_repr",
    "rootstate_dealloc",
    "rootstate_relate_unlocked",
    "rootstate_relate",
    "rootstate_traverse_unlocked",
    "rootstate_traverse",
    "rootstate_getattr_unlocked",
    "rootstate_dir_unlocked",
    // phase 5: module state and init
    "module_gc_traverse",
    "module_gc_clear",
    "module_free",
    "module_exec",
    "NyStdTypes_init_once",
    // phase 5: shared data and init (data.rs)
    "heapyc_def",
    "xt_error",
    "NyStdTypes_HeapDef",
    "NyStdTypes_init",
    "rm",
    "rm_mutex",
    "tracer_mutex",
    "heapy_py314_interp_qsbr_adj",
    "rootstate_init",
    "dlptr_malloc_stats",
    "dlptr__PyObject_DebugMallocStats",
    "dlptr__Py_RefTotal",
    "xmemstats_init",
    // phase 5: C debug flag for stop-the-world
    "_world_stopped",
];

/// The target Python's include directory and sys.hexversion (PY_VERSION_HEX,
/// which bindgen cannot evaluate from the headers).
fn python_info() -> (String, u64) {
    let python = env::var("PYO3_PYTHON")
        .or_else(|_| env::var("PYTHON_SYS_EXECUTABLE"))
        .unwrap_or_else(|_| "python3".to_string());
    let out = Command::new(&python)
        .args(["-c", "import sys, sysconfig; print(sysconfig.get_paths()['include']); print(sys.hexversion)"])
        .output()
        .unwrap_or_else(|e| panic!("could not run {python}: {e}"));
    assert!(out.status.success(), "{python} failed to report its include dir");
    let text = String::from_utf8(out.stdout).unwrap();
    let mut lines = text.lines();
    let inc = lines.next().unwrap().trim().to_string();
    let hex = lines.next().unwrap().trim().parse().unwrap();
    (inc, hex)
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let heapy = manifest.join("../src/heapy");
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
             |_PyObject_GetManagedDict|PyUnicode_EqualToUTF8|_PySet_NextEntry",
        )
        // One set of core CPython object types: take them from pyo3-ffi.
        .blocklist_type("_object|PyObject|PyVarObject|_typeobject|PyTypeObject|Py_ssize_t|Py_hash_t")
        .raw_line("#[allow(unused_imports)] use pyo3_ffi::{PyObject, PyVarObject, PyTypeObject, Py_ssize_t, Py_hash_t};")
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

    // --- C sources ----------------------------------------------------------
    let mut build = cc::Build::new();
    build
        .include(&inc)
        .include(&inc_internal)
        .include(&manifest)
        .flag("-UNDEBUG")
        .warnings(false);
    for name in PORTED {
        build.define(&format!("NY_RUST_{name}"), None);
    }
    for src in C_SOURCES {
        build.file(heapy.join(src));
    }
    build.compile("heapyc_c");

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

    // Rust side of PORTED: `#[cfg_attr(ported = "<name>", no_mangle)]`.
    let values: Vec<String> = PORTED.iter().map(|n| format!("\"{n}\"")).collect();
    println!("cargo:rustc-check-cfg=cfg(ported, values({}))", values.join(", "));
    for name in PORTED {
        println!("cargo:rustc-cfg=ported=\"{name}\"");
    }
}
