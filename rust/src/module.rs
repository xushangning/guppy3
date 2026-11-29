//! Module-level functions of heapyc (from src/heapy/heapyc.c, xmemstats.c).

use pyo3_ffi::{PyObject, PyTypeObject};

use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::util::{none, py_bool};

type ModuleFn = unsafe extern "C" fn(*mut PyObject, *mut PyObject) -> *mut PyObject;

/// `has_deferred_refcount(obj)`: always False on the GIL build.
#[cfg_attr(ported = "hp_has_deferred_refcount", no_mangle)]
pub unsafe extern "C" fn hp_has_deferred_refcount(_self: *mut PyObject, _op: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe { py_bool(false) })
}
check_sig!(hp_has_deferred_refcount: ModuleFn);

const RULE: &str = "======================================================================\n";

/// `xmemstats()`: print the memory statistics this system provides to stderr.
/// The C functions found at module init (xmemstats.c) print to C's stderr,
/// which is unbuffered like Rust's, so the output stays in order.
#[cfg_attr(ported = "hp_xmemstats", no_mangle)]
pub unsafe extern "C" fn hp_xmemstats(_self: *mut PyObject, _args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        if let Some(stats) = dlptr__PyObject_DebugMallocStats {
            eprint!("{RULE}Output from _PyObject_DebugMallocStats()\n\n");
            stats(stderr);
        }
        if let Some(stats) = dlptr_malloc_stats {
            eprint!("{RULE}Output from malloc_stats\n\n");
            stats();
        }
        if !dlptr__Py_RefTotal.is_null() {
            eprint!(
                "{RULE}Other statistics\n\nTotal reference count              =         {:12}\n",
                *dlptr__Py_RefTotal
            );
        }
        eprint!("{RULE}");
        none()
    })
}
check_sig!(hp_xmemstats: ModuleFn);

// ---- module state and initialization ---------------------------------------

use std::ffi::{c_int, c_void};
use std::ptr::null_mut;

use pyo3_ffi as py;

unsafe fn state(m: *mut PyObject) -> *mut HeapycState {
    crate::util::module_state(m)
}

/// The references held by the module state, in a fixed order.
unsafe fn state_refs(ms: *mut HeapycState) -> [*mut *mut PyObject; 12] {
    let s = &mut *ms;
    [
        (&raw mut s.HeapView_Type).cast(),
        (&raw mut s.Horizon_Type).cast(),
        (&raw mut s.NodeGraph_Type).cast(),
        (&raw mut s.NodeGraphIter_Type).cast(),
        (&raw mut s.NodeTuple_Type).cast(),
        (&raw mut s.ObjectClassifier_Type).cast(),
        (&raw mut s.Relation_Type).cast(),
        (&raw mut s.RootState_Type).cast(),
        &raw mut s.RootState,
        &raw mut s.HandleSignalException,
        &raw mut s.gc_mod,
        &raw mut s.sets_mod,
    ]
}

#[cfg_attr(ported = "module_gc_traverse", no_mangle)]
pub unsafe extern "C" fn module_gc_traverse(
    m: *mut PyObject,
    visit: Option<unsafe extern "C" fn(*mut PyObject, *mut c_void) -> c_int>,
    arg: *mut c_void,
) -> c_int {
    let ms = state(m);
    for p in state_refs(ms) {
        visit!(visit, arg, *p);
    }
    // RootState is not a GC type, but while the singleton exists the
    // module holds an extra reference to its type (see the C comment on
    // the use-after-clear hazard this accepts).
    if !(*ms).RootState.is_null() {
        visit!(visit, arg, (*ms).RootState_Type);
    }
    0
}
check_sig!(module_gc_traverse: unsafe extern "C" fn(*mut PyObject, Option<unsafe extern "C" fn(*mut PyObject, *mut c_void) -> c_int>, *mut c_void) -> c_int);

#[cfg_attr(ported = "module_gc_clear", no_mangle)]
pub unsafe extern "C" fn module_gc_clear(m: *mut PyObject) -> c_int {
    for p in state_refs(state(m)) {
        py::Py_XDECREF(std::mem::replace(&mut *p, null_mut()));
    }
    0
}
check_sig!(module_gc_clear: unsafe extern "C" fn(*mut PyObject) -> c_int);

#[cfg_attr(ported = "module_free", no_mangle)]
pub unsafe extern "C" fn module_free(m: *mut c_void) {
    module_gc_clear(m.cast());
}
check_sig!(module_free: unsafe extern "C" fn(*mut c_void));

/// Create a type from `spec` (NyModule_AddTypeWithSpec): optionally add it
/// to the module, and store a reference in `*state`.
unsafe fn add_type_with_spec(m: *mut PyObject, spec: *mut PyType_Spec, bases: *mut PyObject, add: bool, state: *mut *mut PyTypeObject) -> c_int {
    let t = py::PyType_FromModuleAndSpec(m, spec.cast(), bases);
    if t.is_null() {
        return -1;
    }
    if add && py::PyModule_AddType(m, t.cast()) == -1 {
        py::Py_DECREF(t);
        return -1;
    }
    if state.is_null() {
        py::Py_DECREF(t);
    } else {
        *state = t.cast();
    }
    0
}

/// Py_mod_exec: import setsc, create the types and singletons, and fill in
/// heapyc's own heap definitions.
#[cfg_attr(ported = "module_exec", no_mangle)]
pub unsafe extern "C" fn module_exec(m: *mut PyObject) -> c_int {
    ffi_guard(|| unsafe {
        let ms = state(m);
        if import_sets(ms) == -1 {
            return -1;
        }
        rootstate_init();
        let s = &mut *ms;
        let types: [(*mut PyType_Spec, *mut PyObject, bool, *mut *mut PyTypeObject); 8] = [
            ((&raw mut crate::tables::NyHeapView_Spec).cast(), null_mut(), true, &raw mut s.HeapView_Type),
            ((&raw mut crate::tables::NyHorizon_Spec).cast(), null_mut(), true, &raw mut s.Horizon_Type),
            ((&raw mut crate::tables::NyNodeGraph_Spec).cast(), null_mut(), true, &raw mut s.NodeGraph_Type),
            ((&raw mut crate::tables::NyNodeGraphIter_Spec).cast(), null_mut(), false, &raw mut s.NodeGraphIter_Type),
            ((&raw mut crate::tables::NyNodeTuple_Spec).cast(), (&raw mut py::PyTuple_Type).cast(), false, &raw mut s.NodeTuple_Type),
            ((&raw mut crate::tables::NyObjectClassifier_Spec).cast(), null_mut(), true, &raw mut s.ObjectClassifier_Type),
            ((&raw mut crate::tables::NyRelation_Spec).cast(), null_mut(), true, &raw mut s.Relation_Type),
            ((&raw mut crate::tables::NyRootState_Spec).cast(), null_mut(), true, &raw mut s.RootState_Type),
        ];
        for (spec, bases, add, slot) in types {
            if add_type_with_spec(m, spec, bases, add, slot) == -1 {
                return -1;
            }
        }
        let rs_type = s.RootState_Type;
        s.RootState = ((*rs_type).tp_alloc.expect("RootState type without tp_alloc"))(rs_type, 0);
        if py::PyModule_AddObjectRef(m, c"RootState".as_ptr(), s.RootState) == -1 {
            return -1;
        }
        s.HandleSignalException =
            py::PyErr_NewException(c"guppy.heapy.heapyc.HandleSignalException".as_ptr(), null_mut(), null_mut());
        if py::PyModule_AddObjectRef(m, c"HandleSignalException".as_ptr(), s.HandleSignalException) == -1 {
            return -1;
        }
        s.gc_mod = py::PyImport_ImportModule(c"gc".as_ptr());
        if s.gc_mod.is_null() {
            return -1;
        }
        // Keeps the memory behind setsc's capsules alive.
        s.sets_mod = py::PyImport_ImportModule(c"guppy.sets.setsc".as_ptr());
        if s.sets_mod.is_null() {
            return -1;
        }
        let hd = |type_, size, traverse, relate| NyHeapDef {
            flags: 0,
            type_,
            size,
            traverse,
            relate,
            resv3: null_mut(),
            resv4: null_mut(),
            resv5: null_mut(),
        };
        s.HvTypes_HeapDef = [
            hd(s.NodeGraph_Type, Some(crate::nodegraph::nodegraph_size), Some(crate::nodegraph::nodegraph_traverse), Some(crate::nodegraph::nodegraph_relate)),
            hd(s.RootState_Type, None, Some(crate::rootstate::rootstate_traverse), Some(crate::rootstate::rootstate_relate)),
            hd(s.Horizon_Type, None, None, None),
            hd(null_mut(), None, None, None), // end mark
        ];
        NyStdTypes_init();
        xmemstats_init();
        0
    })
}
check_sig!(module_exec: unsafe extern "C" fn(*mut PyObject) -> c_int);
