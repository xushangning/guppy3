//! Node-set operations heapy uses (from src/heapy/impsets.c): thin calls
//! into guppy.sets.setsc through its NyNodeSet_Exports capsule.

use std::ffi::{c_int, c_void};

use pyo3_ffi as py;
use pyo3_ffi::PyObject;

use crate::ffi::*;
use crate::guard::ffi_guard;

/// Copy of setsc's function table, taken at module init (import_sets).
static mut EXPORTS: Option<NyNodeSet_Exports> = None;

unsafe fn exports() -> &'static NyNodeSet_Exports {
    (*(&raw const EXPORTS)).as_ref().expect("guppy.sets.setsc not imported yet")
}

/// Import the setsc capsule; called from the module's exec slot.
#[cfg_attr(ported = "import_sets", no_mangle)]
pub unsafe extern "C" fn import_sets(ms: *mut HeapycState) -> c_int {
    ffi_guard(|| unsafe {
        let e = py::PyCapsule_Import(c"guppy.sets.setsc.NyNodeSet_Exports".as_ptr(), 0).cast::<NyNodeSet_Exports>();
        if e.is_null() {
            return -1;
        }
        (*ms).nodeset_exports = e;
        *(&raw mut EXPORTS) = Some(*e);
        0
    })
}
check_sig!(import_sets: unsafe extern "C" fn(*mut HeapycState) -> c_int);

/// Define `name(args) -> ret` forwarding to the exported setsc function.
macro_rules! forward {
    ($(#[$doc:meta])* $cfg:literal $name:ident => $field:ident ( $($arg:ident : $ty:ty),* ) -> $ret:ty) => {
        $(#[$doc])*
        #[cfg_attr(ported = $cfg, no_mangle)]
        pub unsafe extern "C" fn $name($($arg: $ty),*) -> $ret {
            (exports().$field.expect(concat!("setsc lacks ", stringify!($field))))($($arg),*)
        }
        check_sig!($name: unsafe extern "C" fn($($ty),*) -> $ret);
    };
}

forward!(/// A new mutable node set.
    "NyMutNodeSet_New" NyMutNodeSet_New => newMut(ms: *mut SetscState) -> *mut NyNodeSetObject);
forward!(/// A new mutable node set with a hiding tag.
    "NyMutNodeSet_NewHiding" NyMutNodeSet_NewHiding => newMutHiding(ms: *mut SetscState, tag: *mut PyObject) -> *mut NyNodeSetObject);
forward!(/// A new mutable node set with the given NS_* flags.
    "NyMutNodeSet_NewFlags" NyMutNodeSet_NewFlags => newMutFlags(ms: *mut SetscState, flags: c_int) -> *mut NyNodeSetObject);
forward!(/// Add obj; returns 1 if it was already there, 0 if added, -1 on error.
    "NyNodeSet_setobj" NyNodeSet_setobj => setobj(v: *mut NyNodeSetObject, obj: *mut PyObject) -> c_int);
forward!(/// Remove obj; returns whether it was there, -1 on error.
    "NyNodeSet_clrobj" NyNodeSet_clrobj => clrobj(v: *mut NyNodeSetObject, obj: *mut PyObject) -> c_int);
forward!(/// Whether obj is in the set, -1 on error.
    "NyNodeSet_hasobj" NyNodeSet_hasobj => hasobj(v: *mut NyNodeSetObject, obj: *mut PyObject) -> c_int);
forward!(/// Call visit for every element until it returns non-zero.
    "NyNodeSet_iterate" NyNodeSet_iterate => iterate(ns: *mut NyNodeSetObject, visit: Option<unsafe extern "C" fn(*mut PyObject, *mut c_void) -> c_int>, arg: *mut c_void) -> c_int);
forward!(/// An immutable copy.
    "NyImmNodeSet_NewCopy" NyImmNodeSet_NewCopy => newImmCopy(v: *mut NyNodeSetObject) -> *mut NyNodeSetObject);
forward!(/// An immutable set of one element.
    "NyImmNodeSet_NewSingleton" NyImmNodeSet_NewSingleton => newImmSingleton(ms: *mut SetscState, element: *mut PyObject, hiding_tag: *mut PyObject) -> *mut NyNodeSetObject);
forward!(/// Make *nsp immutable, possibly replacing it.
    "NyNodeSet_be_immutable" NyNodeSet_be_immutable => be_immutable(nsp: *mut *mut NyNodeSetObject) -> c_int);
forward!(/// Initialize a stop-the-world node set that lives on the stack.
    "NySTWMutNodeSet_InitOnStack" NySTWMutNodeSet_InitOnStack => initStw(ms: *mut SetscState, v: *mut NyNodeSetObject) -> c_int);
forward!(/// Release a node set initialized with NySTWMutNodeSet_InitOnStack.
    "NySTWMutNodeSet_Destroy" NySTWMutNodeSet_Destroy => destroyStw(v: *mut NyNodeSetObject) -> ());
