//! Shared data of heapyc that is not a table of the type objects: the module
//! definition, the error ExtraType, the builtin-type heap definitions, the
//! horizon registry and the symbols found at init. Each is exported under
//! its C name (when listed in PORTED), so the remaining C code shares it.
#![allow(non_upper_case_globals)]

use std::ffi::{c_char, c_int, c_void};
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::Once;

use pyo3_ffi as py;

use crate::ffi;
use crate::tables::*;

macro_rules! fnptr {
    ($f:expr) => {
        unsafe { std::mem::transmute::<*const (), _>($f as *const ()) }
    };
}

// ---- the module ----------------------------------------------------------------

static mut module_slots: [py::PyModuleDef_Slot; 4] = [
    py::PyModuleDef_Slot { slot: py::Py_mod_exec, value: ffi::module_exec as *mut c_void },
    py::PyModuleDef_Slot { slot: py::Py_mod_multiple_interpreters, value: py::Py_MOD_PER_INTERPRETER_GIL_SUPPORTED },
    py::PyModuleDef_Slot { slot: py::Py_mod_gil, value: py::Py_MOD_GIL_NOT_USED },
    py::PyModuleDef_Slot { slot: 0, value: null_mut() },
];

/// The module definition. Types find their module (and its state) by it,
/// so the C and Rust code must share this one object.
#[cfg_attr(ported = "heapyc_def", no_mangle)]
pub static mut heapyc_def: py::PyModuleDef = py::PyModuleDef {
    m_base: py::PyModuleDef_HEAD_INIT,
    m_name: c"heapyc".as_ptr(),
    m_doc: heapyc_doc.as_ptr(),
    m_size: size_of::<ffi::HeapycState>() as isize,
    m_methods: (&raw mut module_methods).cast(),
    m_slots: (&raw mut module_slots).cast(),
    m_traverse: Some(fnptr!(ffi::module_gc_traverse)),
    m_clear: Some(fnptr!(ffi::module_gc_clear)),
    m_free: Some(fnptr!(ffi::module_free)),
};

// ---- ExtraType returned on errors ---------------------------------------------------

/// The ExtraType hv_extra_type returns on failure: every operation fails.
#[cfg_attr(ported = "xt_error", no_mangle)]
pub static mut xt_error: ffi::ExtraType = ffi::ExtraType {
    xt_type: null_mut(),
    xt_size: Some(fnptr!(ffi::xt_error_size)),
    xt_traverse: Some(fnptr!(ffi::xt_error_traverse)),
    xt_relate: Some(fnptr!(ffi::xt_error_relate)),
    xt_next: null_mut(),
    xt_base: null_mut(),
    xt_he_xt: null_mut(),
    xt_he_traverse: None,
    xt_hv: null_mut(),
    xt_weak_type: null_mut(),
    xt_hd: null_mut(),
    xt_he_offs: 0,
    xt_trav_code: 0,
};

// ---- heap definitions of builtin types -------------------------------------------

const fn heapdef(traverse: Option<unsafe extern "C" fn(*mut ffi::NyHeapTraverse) -> c_int>, relate: unsafe extern "C" fn(*mut ffi::NyHeapRelate) -> c_int) -> ffi::NyHeapDef {
    ffi::NyHeapDef {
        flags: 0,
        type_: null_mut(), // filled in by NyStdTypes_init_once
        size: None,
        traverse,
        relate: Some(relate),
        resv3: null_mut(),
        resv4: null_mut(),
        resv5: null_mut(),
    }
}

/// How heapy traverses and relates builtin types, in the order of
/// NyStdTypes_init_once's type list.
#[cfg_attr(ported = "NyStdTypes_HeapDef", no_mangle)]
pub static mut NyStdTypes_HeapDef: [ffi::NyHeapDef; 15] = [
    heapdef(Some(fnptr!(ffi::dict_traverse)), fnptr!(ffi::dict_relate)),
    heapdef(None, fnptr!(ffi::list_relate)),
    heapdef(None, fnptr!(ffi::tuple_relate)),
    heapdef(None, fnptr!(ffi::set_relate)),
    heapdef(None, fnptr!(ffi::set_relate)), // frozenset
    heapdef(None, fnptr!(ffi::function_relate)),
    heapdef(None, fnptr!(ffi::module_relate)),
    heapdef(Some(fnptr!(ffi::frame_traverse)), fnptr!(ffi::frame_relate)),
    heapdef(None, fnptr!(ffi::traceback_relate)),
    heapdef(None, fnptr!(ffi::cell_relate)),
    heapdef(None, fnptr!(ffi::meth_relate)),
    heapdef(Some(fnptr!(ffi::code_traverse)), fnptr!(ffi::code_relate)),
    heapdef(Some(fnptr!(ffi::type_traverse)), fnptr!(ffi::type_relate)),
    heapdef(None, fnptr!(ffi::dictproxy_relate)),
    ffi::NyHeapDef { flags: 0, type_: null_mut(), size: None, traverse: None, relate: None, resv3: null_mut(), resv4: null_mut(), resv5: null_mut() },
];

/// Fill in NyStdTypes_HeapDef's types (they are not constants), once.
#[cfg_attr(ported = "NyStdTypes_init", no_mangle)]
pub unsafe extern "C" fn NyStdTypes_init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe { ffi::NyStdTypes_init_once() });
}
check_sig!(NyStdTypes_init: unsafe extern "C" fn());

// ---- horizons ---------------------------------------------------------------------

/// The list of live horizons (see horizon.rs).
#[cfg_attr(ported = "rm", no_mangle)]
pub static mut rm: ffi::NyHorizonRegistry = ffi::NyHorizonRegistry { horizons: null_mut() };
/// Protects `rm` and the horizons' node sets.
#[cfg_attr(ported = "rm_mutex", no_mangle)]
pub static mut rm_mutex: ffi::PyMutex = unsafe { std::mem::zeroed() };
/// Serializes installing and removing the PyRefTracer.
#[cfg_attr(ported = "tracer_mutex", no_mangle)]
pub static mut tracer_mutex: ffi::PyMutex = unsafe { std::mem::zeroed() };

// ---- root state ---------------------------------------------------------------------

/// Byte correction for interpreter-state fields after `qsbr`, which grew by
/// a pointer between 3.14.3 and 3.14.4
/// (https://github.com/zhuyifei1999/guppy3/issues/53).
#[cfg_attr(ported = "heapy_py314_interp_qsbr_adj", no_mangle)]
pub static mut heapy_py314_interp_qsbr_adj: isize = 0;

/// Compute heapy_py314_interp_qsbr_adj from the compile-time and run-time
/// 3.14 micro versions, once.
///
/// The C version also prepares the member table of the C
/// rootstate_getattr_unlocked; switch both back to C together.
#[cfg_attr(ported = "rootstate_init", no_mangle)]
pub unsafe extern "C" fn rootstate_init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let built = (ffi::PY_VERSION_HEX >> 8) & 0xff;
        let running = (py::Py_Version >> 8) & 0xff;
        let step = std::mem::align_of::<u64>().max(size_of::<*mut c_void>()) as isize;
        *(&raw mut heapy_py314_interp_qsbr_adj) = if built < 4 && running >= 4 {
            step // built without the larger qsbr, running with it
        } else if built >= 4 && running < 4 {
            -step
        } else {
            0
        };
    });
}
check_sig!(rootstate_init: unsafe extern "C" fn());

// ---- extra memory statistics ------------------------------------------------------------

#[cfg_attr(ported = "dlptr_malloc_stats", no_mangle)]
pub static mut dlptr_malloc_stats: Option<unsafe extern "C" fn()> = None;
#[cfg_attr(ported = "dlptr__PyObject_DebugMallocStats", no_mangle)]
pub static mut dlptr__PyObject_DebugMallocStats: Option<unsafe extern "C" fn(*mut ffi::FILE) -> c_int> = None;
#[cfg_attr(ported = "dlptr__Py_RefTotal", no_mangle)]
pub static mut dlptr__Py_RefTotal: *mut isize = null_mut();

extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}
const RTLD_DEFAULT: *mut c_void = null_mut();

/// Look up the optional statistics functions in the running process, once.
#[cfg_attr(ported = "xmemstats_init", no_mangle)]
pub unsafe extern "C" fn xmemstats_init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let sym = |name: &std::ffi::CStr| dlsym(RTLD_DEFAULT, name.as_ptr());
        *(&raw mut dlptr_malloc_stats) = std::mem::transmute::<*mut c_void, _>(sym(c"malloc_stats"));
        *(&raw mut dlptr__PyObject_DebugMallocStats) = std::mem::transmute::<*mut c_void, _>(sym(c"_PyObject_DebugMallocStats"));
        *(&raw mut dlptr__Py_RefTotal) = sym(c"_Py_RefTotal").cast();
    });
}
check_sig!(xmemstats_init: unsafe extern "C" fn());
