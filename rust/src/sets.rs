//! Node sets of guppy.sets.setsc (sets of objects by address), reached
//! through its NyNodeSet_Exports capsule (src/heapy/impsets.c).

use std::ffi::c_int;
use std::sync::OnceLock;

use pyo3::prelude::*;

use crate::ffi::{NyNodeSetObject, NyNodeSet_Exports};
use crate::visit::{with_visitor, Flow};

struct Exports(NyNodeSet_Exports);
// SAFETY: a table of function pointers and static type objects of setsc,
// which stays loaded (sys.modules holds it).
unsafe impl Send for Exports {}
unsafe impl Sync for Exports {}

static EXPORTS: OnceLock<Exports> = OnceLock::new();

/// Import setsc's capsule; done at module init, before any use.
pub fn import_sets(py: Python<'_>) -> PyResult<()> {
    // SAFETY: the capsule holds a NyNodeSet_Exports, which we copy.
    let e = unsafe { pyo3::ffi::PyCapsule_Import(c"guppy.sets.setsc.NyNodeSet_Exports".as_ptr(), 0) }.cast::<NyNodeSet_Exports>();
    if e.is_null() {
        return Err(PyErr::fetch(py));
    }
    // SAFETY: as above.
    let _ = EXPORTS.set(Exports(unsafe { *e }));
    Ok(())
}

fn ex() -> &'static NyNodeSet_Exports {
    &EXPORTS.get().expect("guppy.sets.setsc imported at module init").0
}

/// A setsc function from the table.
macro_rules! f {
    ($name:ident) => {
        ex().$name.expect(concat!("setsc lacks ", stringify!($name)))
    };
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
        Self::from_new(py, unsafe { f!(newMut)(ex().ms) })
    }

    /// A new mutable set with a hiding tag: a HeapView with the same tag
    /// does not see it.
    pub fn new_hiding(py: Python<'py>, tag: Option<&Bound<'py, PyAny>>) -> PyResult<Self> {
        let tag = tag.map_or(std::ptr::null_mut(), |t| t.as_ptr());
        // SAFETY: as above; setsc takes its own reference to tag.
        Self::from_new(py, unsafe { f!(newMutHiding)(ex().ms, tag) })
    }

    /// A new mutable set with the given NS_* flags.
    pub fn new_flags(py: Python<'py>, flags: c_int) -> PyResult<Self> {
        // SAFETY: as above.
        Self::from_new(py, unsafe { f!(newMutFlags)(ex().ms, flags) })
    }

    /// An immutable set of one element.
    pub fn singleton(element: &Bound<'py, PyAny>, tag: Option<&Bound<'py, PyAny>>) -> PyResult<Self> {
        let tag = tag.map_or(std::ptr::null_mut(), |t| t.as_ptr());
        // SAFETY: as above.
        Self::from_new(element.py(), unsafe { f!(newImmSingleton)(ex().ms, element.as_ptr(), tag) })
    }

    /// `obj` as a node set, if it is one.
    pub fn of(obj: &Bound<'py, PyAny>) -> Option<Self> {
        is_nodeset(obj).then(|| NodeSet(obj.clone()))
    }

    /// Add `obj`; returns whether it was already there.
    pub fn insert(&self, obj: &Bound<'py, PyAny>) -> PyResult<bool> {
        // SAFETY: a live node set and object.
        check(self.0.py(), unsafe { f!(setobj)(self.ptr(), obj.as_ptr()) }).map(|r| r != 0)
    }

    /// Remove `obj`; returns whether it was there.
    pub fn remove(&self, obj: &Bound<'py, PyAny>) -> PyResult<bool> {
        // SAFETY: as above.
        check(self.0.py(), unsafe { f!(clrobj)(self.ptr(), obj.as_ptr()) }).map(|r| r != 0)
    }

    pub fn contains(&self, obj: &Bound<'py, PyAny>) -> PyResult<bool> {
        // SAFETY: as above.
        check(self.0.py(), unsafe { f!(hasobj)(self.ptr(), obj.as_ptr()) }).map(|r| r != 0)
    }

    /// Call `f` for each element (by address order) until it breaks.
    pub fn for_each(&self, f: impl FnMut(Borrowed<'_, 'py, PyAny>) -> Flow) -> PyResult<bool> {
        // SAFETY: setsc's iteration of a live set with our visitproc.
        with_visitor(self.0.py(), f, |visit, arg| unsafe { f!(iterate)(self.ptr(), Some(visit), arg) })
    }

    /// Make the set immutable; setsc may replace it with a new object.
    pub fn freeze(self) -> PyResult<Self> {
        let py = self.0.py();
        let mut p = self.0.into_ptr().cast::<NyNodeSetObject>();
        // SAFETY: be_immutable takes over our reference and leaves a
        // reference to the result in `p` (or NULL on error).
        let r = unsafe { f!(be_immutable)(&mut p) };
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
        Self::from_new(self.0.py(), unsafe { f!(newImmCopy)(self.ptr()) })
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

/// Remove `obj` from a node set by pointer; for the Horizon's ref tracer,
/// which must not touch reference counts. -1 on error.
///
/// # Safety
/// `ns` must be a live node set.
pub unsafe fn clear_raw(ns: *mut NyNodeSetObject, obj: *mut pyo3::ffi::PyObject) -> c_int {
    // SAFETY: per the contract.
    unsafe { f!(clrobj)(ns, obj) }
}
