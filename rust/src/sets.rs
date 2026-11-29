//! Node sets of guppy.sets.setsc, reached through its NyNodeSet_Exports
//! capsule (src/heapy/impsets.c): [`NodeSet`] is the safe interface; the
//! `Ny*` functions are the raw one, still used by code that is not yet
//! converted.

use std::ffi::{c_int, c_void};

use pyo3::ffi as py;
use pyo3::ffi::PyObject;

use crate::ffi::*;
use crate::guard::ffi_guard;

/// Copy of setsc's function table, taken at module init (import_sets).
static mut EXPORTS: Option<NyNodeSet_Exports> = None;

unsafe fn exports() -> &'static NyNodeSet_Exports {
    (*(&raw const EXPORTS)).as_ref().expect("guppy.sets.setsc not imported yet")
}

/// Import the setsc capsule; called from the module's exec slot.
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

/// Define `name(args) -> ret` forwarding to the exported setsc function.
macro_rules! forward {
    ($(#[$doc:meta])* $cfg:literal $name:ident => $field:ident ( $($arg:ident : $ty:ty),* ) -> $ret:ty) => {
        $(#[$doc])*
        pub unsafe extern "C" fn $name($($arg: $ty),*) -> $ret {
            (exports().$field.expect(concat!("setsc lacks ", stringify!($field))))($($arg),*)
        }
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

// ---- safe interface -----------------------------------------------------------

use pyo3::prelude::*;

use crate::visit::{with_visitor, Flow};

fn ex() -> &'static NyNodeSet_Exports {
    // SAFETY: filled in by import_sets at module init, before any use; the
    // module keeps setsc (and so the table) alive.
    unsafe { exports() }
}

/// A result of a setsc function: NULL or -1 means a Python exception is set.
fn check(py: Python<'_>, r: c_int) -> PyResult<c_int> {
    if r == -1 {
        Err(PyErr::fetch(py))
    } else {
        Ok(r)
    }
}

/// A setsc node set (mutable or immutable): a set of objects by address.
#[derive(Clone)]
pub struct NodeSet<'py>(Bound<'py, PyAny>);

impl<'py> NodeSet<'py> {
    fn from_new(py: Python<'py>, ns: *mut NyNodeSetObject) -> PyResult<Self> {
        // SAFETY: a new reference from setsc, or NULL with an exception set.
        unsafe { Bound::from_owned_ptr_or_err(py, ns.cast()) }.map(NodeSet)
    }

    fn ptr(&self) -> *mut NyNodeSetObject {
        self.0.as_ptr().cast()
    }

    /// A new mutable set.
    pub fn new(py: Python<'py>) -> PyResult<Self> {
        // SAFETY: setsc's constructor with its own state.
        Self::from_new(py, unsafe { NyMutNodeSet_New(ex().ms) })
    }

    /// A new mutable set with a hiding tag: a HeapView with the same tag
    /// does not see it.
    pub fn new_hiding(py: Python<'py>, tag: Option<&Bound<'py, PyAny>>) -> PyResult<Self> {
        let tag = tag.map_or(std::ptr::null_mut(), |t| t.as_ptr());
        // SAFETY: as above; setsc takes its own reference to tag.
        Self::from_new(py, unsafe { NyMutNodeSet_NewHiding(ex().ms, tag) })
    }

    /// A new mutable set with the given NS_* flags.
    pub fn new_flags(py: Python<'py>, flags: c_int) -> PyResult<Self> {
        // SAFETY: as above.
        Self::from_new(py, unsafe { NyMutNodeSet_NewFlags(ex().ms, flags) })
    }

    /// An immutable set of one element.
    pub fn singleton(element: &Bound<'py, PyAny>, tag: Option<&Bound<'py, PyAny>>) -> PyResult<Self> {
        let tag = tag.map_or(std::ptr::null_mut(), |t| t.as_ptr());
        // SAFETY: as above.
        Self::from_new(element.py(), unsafe { NyImmNodeSet_NewSingleton(ex().ms, element.as_ptr(), tag) })
    }

    /// `obj` as a node set, if it is one.
    pub fn of(obj: &Bound<'py, PyAny>) -> Option<Self> {
        is_nodeset(obj).then(|| NodeSet(obj.clone()))
    }

    /// Add `obj`; returns whether it was already there.
    pub fn insert(&self, obj: &Bound<'py, PyAny>) -> PyResult<bool> {
        // SAFETY: a live node set and object.
        check(self.0.py(), unsafe { NyNodeSet_setobj(self.ptr(), obj.as_ptr()) }).map(|r| r != 0)
    }

    /// Remove `obj`; returns whether it was there.
    pub fn remove(&self, obj: &Bound<'py, PyAny>) -> PyResult<bool> {
        // SAFETY: as above.
        check(self.0.py(), unsafe { NyNodeSet_clrobj(self.ptr(), obj.as_ptr()) }).map(|r| r != 0)
    }

    pub fn contains(&self, obj: &Bound<'py, PyAny>) -> PyResult<bool> {
        // SAFETY: as above.
        check(self.0.py(), unsafe { NyNodeSet_hasobj(self.ptr(), obj.as_ptr()) }).map(|r| r != 0)
    }

    /// Call `f` for each element (by address order) until it breaks.
    pub fn for_each(&self, f: impl FnMut(Borrowed<'_, 'py, PyAny>) -> Flow) -> PyResult<bool> {
        // SAFETY: setsc's iteration of a live set with our visitproc.
        with_visitor(self.0.py(), f, |visit, arg| unsafe { NyNodeSet_iterate(self.ptr(), Some(visit), arg) })
    }

    /// Make the set immutable; setsc may replace it with a new object.
    pub fn freeze(self) -> PyResult<Self> {
        let py = self.0.py();
        let mut p = self.0.into_ptr().cast::<NyNodeSetObject>();
        // SAFETY: be_immutable takes over our reference and leaves a
        // reference to the result in `p` (or NULL on error).
        let r = unsafe { NyNodeSet_be_immutable(&mut p) };
        if r == -1 {
            // SAFETY: on error p still holds our reference, or NULL.
            unsafe { pyo3::ffi::Py_XDECREF(p.cast()) };
            return Err(PyErr::fetch(py));
        }
        Self::from_new(py, p)
    }

    /// An immutable copy.
    pub fn immutable_copy(&self) -> PyResult<Self> {
        // SAFETY: a live node set.
        Self::from_new(self.0.py(), unsafe { NyImmNodeSet_NewCopy(self.ptr()) })
    }

    pub fn as_any(&self) -> &Bound<'py, PyAny> {
        &self.0
    }

    pub fn into_any(self) -> Bound<'py, PyAny> {
        self.0
    }
}

fn type_check(obj: &Bound<'_, PyAny>, t: *mut pyo3::ffi::PyTypeObject) -> bool {
    // SAFETY: a live object and a type object owned by setsc.
    unsafe { pyo3::ffi::PyObject_TypeCheck(obj.as_ptr(), t) != 0 }
}

pub fn is_nodeset(obj: &Bound<'_, PyAny>) -> bool {
    type_check(obj, ex().nodeset_type)
}

pub fn is_mutnodeset(obj: &Bound<'_, PyAny>) -> bool {
    type_check(obj, ex().mutnodeset_type)
}

pub fn is_immnodeset(obj: &Bound<'_, PyAny>) -> bool {
    type_check(obj, ex().immnodeset_type)
}

/// The exact ImmNodeSet type.
pub fn immnodeset_type() -> *mut pyo3::ffi::PyTypeObject {
    ex().immnodeset_type
}
