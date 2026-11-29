//! The heapyc module: its functions and its initialization (from
//! src/heapy/heapyc.c, xmemstats.c).

use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;
use std::sync::OnceLock;

use pyo3::ffi as py;
use pyo3::ffi::{PyObject, PyTypeObject};
use pyo3::prelude::*;

use crate::ffi::*;
use crate::guard::ffi_guard;

/// The module's functions and objects; called by the `#[pymodule]` init.
pub fn init(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(has_deferred_refcount, m)?)?;
    m.add_function(wrap_pyfunction!(xmemstats, m)?)?;
    m.add_class::<crate::heapview::HeapView>()?;
    m.add_class::<crate::nodegraph::NodeGraph>()?;
    m.add_class::<crate::classifier::ObjectClassifier>()?;
    m.add_class::<crate::relation::Relation>()?;
    m.add_class::<crate::horizon::Horizon>()?;
    {
        let py = m.py();
        // SAFETY: module init runs once, before any use of the state.
        let s = unsafe { &mut *crate::util::state() };
        s.NodeGraph_Type = py.get_type::<crate::nodegraph::NodeGraph>().into_ptr().cast();
        s.NodeGraphIter_Type = py.get_type::<crate::nodegraph::NodeGraphIter>().into_ptr().cast();
        s.ObjectClassifier_Type = py.get_type::<crate::classifier::ObjectClassifier>().into_ptr().cast();
        s.HeapView_Type = py.get_type::<crate::heapview::HeapView>().into_ptr().cast();
        s.Horizon_Type = py.get_type::<crate::horizon::Horizon>().into_ptr().cast();
        s.Relation_Type = py.get_type::<crate::relation::Relation>().into_ptr().cast();
    }
    if unsafe { module_exec(m.as_ptr()) } == -1 {
        return Err(PyErr::fetch(m.py()));
    }
    // pyo3's add_* list names in __all__; the C module has none.
    m.delattr("__all__")
}

#[pyfunction]
#[pyo3(signature = (object, /), text_signature = "($self, object, /)")]
#[doc = "has_deferred_refcount(target:object)\n\nReturns whether the given object uses deferred refcount (freethreading-only).\n"]
fn has_deferred_refcount(object: &Bound<'_, PyAny>) -> bool {
    let _ = object;
    false // always on the GIL build
}

/// Optional statistics functions of the running process (xmemstats.c),
/// looked up on first use.
struct MemStatFns {
    malloc_stats: Option<unsafe extern "C" fn()>,
    debug_malloc_stats: Option<unsafe extern "C" fn(*mut FILE) -> c_int>,
    ref_total: *const isize,
}
// SAFETY: plain function and data addresses in this process.
unsafe impl Send for MemStatFns {}
unsafe impl Sync for MemStatFns {}

extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

fn memstat_fns() -> &'static MemStatFns {
    static FNS: OnceLock<MemStatFns> = OnceLock::new();
    FNS.get_or_init(|| {
        // SAFETY: dlsym with RTLD_DEFAULT (NULL) searches the loaded objects;
        // a found symbol has the type its name has in glibc / CPython.
        unsafe {
            let sym = |name: &CStr| dlsym(null_mut(), name.as_ptr());
            MemStatFns {
                malloc_stats: std::mem::transmute::<*mut c_void, _>(sym(c"malloc_stats")),
                debug_malloc_stats: std::mem::transmute::<*mut c_void, _>(sym(c"_PyObject_DebugMallocStats")),
                ref_total: sym(c"_Py_RefTotal").cast(),
            }
        }
    })
}

const RULE: &str = "======================================================================\n";

// Prints to stderr. The C functions found print to C's stderr, which is
// unbuffered like Rust's, so the output stays in order.
#[pyfunction]
#[pyo3(text_signature = "($self, /)")]
#[doc = "xmemstats()\n\nPrint extra memory statistics. What is printed depends on the system\nconfiguration.  "]
fn xmemstats() {
    let fns = memstat_fns();
    if let Some(stats) = fns.debug_malloc_stats {
        eprint!("{RULE}Output from _PyObject_DebugMallocStats()\n\n");
        // SAFETY: CPython's own function, writing to C's stderr.
        unsafe { stats(stderr) };
    }
    if let Some(stats) = fns.malloc_stats {
        eprint!("{RULE}Output from malloc_stats\n\n");
        // SAFETY: glibc's malloc_stats takes no arguments.
        unsafe { stats() };
    }
    if !fns.ref_total.is_null() {
        // SAFETY: _Py_RefTotal is a Py_ssize_t in debug builds of CPython.
        let total = unsafe { *fns.ref_total };
        eprint!("{RULE}Other statistics\n\nTotal reference count              =         {total:12}\n");
    }
    eprint!("{RULE}");
}

// ---- types and state ---------------------------------------------------------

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

/// Import setsc, create the types and singletons, and fill in heapyc's own
/// heap definitions.
pub unsafe fn module_exec(m: *mut PyObject) -> c_int {
    ffi_guard(|| unsafe {
        let ms = crate::util::state();
        if crate::sets::import_sets(ms) == -1 {
            return -1;
        }
        crate::data::rootstate_init();
        let s = &mut *ms;
        let types: [(*mut PyType_Spec, *mut PyObject, bool, *mut *mut PyTypeObject); 2] = [
            ((&raw mut crate::tables::NyNodeTuple_Spec).cast(), (&raw mut py::PyTuple_Type).cast(), false, &raw mut s.NodeTuple_Type),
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
        crate::data::NyStdTypes_init();
        0
    })
}
