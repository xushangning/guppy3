//! The heapyc module: its functions and its initialization (from
//! src/heapy/heapyc.c, xmemstats.c).

use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;
use std::sync::OnceLock;

use pyo3::prelude::*;

use crate::ffi::{stderr, FILE};

pyo3::create_exception!(guppy.heapy.heapyc, HandleSignalException, pyo3::exceptions::PyException);

/// The module's functions and objects; called by the `#[pymodule]` init.
pub fn init(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    crate::sets::import_sets(py)?;
    m.add_function(wrap_pyfunction!(has_deferred_refcount, m)?)?;
    m.add_function(wrap_pyfunction!(xmemstats, m)?)?;
    m.add_class::<crate::heapview::HeapView>()?;
    m.add_class::<crate::horizon::Horizon>()?;
    m.add_class::<crate::nodegraph::NodeGraph>()?;
    m.add_class::<crate::classifier::ObjectClassifier>()?;
    m.add_class::<crate::relation::Relation>()?;
    m.add_class::<crate::rootstate::RootState>()?;
    m.add("RootState", crate::rootstate::root_state(py)?)?;
    m.add("HandleSignalException", py.get_type::<HandleSignalException>())?;
    crate::nodetuple::nodetuple_type(py)?;
    // pyo3's add_* list names in __all__; the C module has none.
    m.delattr("__all__")
}

#[pyfunction]
#[pyo3(signature = (object, /), text_signature = "($self, object, /)")]
// The exact C docstring (trailing newline); `///` would not preserve it.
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
                malloc_stats: std::mem::transmute::<*mut c_void, Option<unsafe extern "C" fn()>>(sym(c"malloc_stats")),
                debug_malloc_stats: std::mem::transmute::<*mut c_void, Option<unsafe extern "C" fn(*mut FILE) -> c_int>>(sym(
                    c"_PyObject_DebugMallocStats",
                )),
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
// The exact C docstring (trailing spaces); `///` would not preserve it.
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
