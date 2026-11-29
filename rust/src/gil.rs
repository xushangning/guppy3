//! Interior mutability for pyclass fields on the GIL build.

use std::cell::{Ref, RefCell, RefMut};

use pyo3::prelude::*;

/// A `RefCell` whose every access needs the GIL token. (build.rs refuses
/// free-threaded Pythons.)
///
/// heapyc's pyclasses are `frozen`, so methods that re-enter Python (and,
/// through it, the same object) never fail pyo3's borrow check; fields that
/// change live in a `GilCell` instead. Keep borrows short, and never drop
/// Python references or call Python code while one is held: either may run
/// code that borrows the same cell again, which panics.
pub struct GilCell<T>(RefCell<T>);

// SAFETY: every access goes through a `Python<'_>` token, so the GIL (held
// for the whole borrow, which never spans a GIL release) serializes threads.
unsafe impl<T: Send> Sync for GilCell<T> {}

impl<T> GilCell<T> {
    pub const fn new(value: T) -> Self {
        GilCell(RefCell::new(value))
    }

    pub fn borrow<'a>(&'a self, _py: Python<'_>) -> Ref<'a, T> {
        self.0.borrow()
    }

    pub fn borrow_mut<'a>(&'a self, _py: Python<'_>) -> RefMut<'a, T> {
        self.0.borrow_mut()
    }

    /// For `__traverse__`, which may run while a method holds a mutable
    /// borrow (allocation can trigger GC); it then skips the field.
    pub fn try_borrow<'a>(&'a self, _py: Python<'_>) -> Option<Ref<'a, T>> {
        self.0.try_borrow().ok()
    }

    /// Replace the value and return the old one, to be dropped by the caller
    /// after the borrow ends.
    pub fn replace(&self, py: Python<'_>, value: T) -> T {
        std::mem::replace(&mut *self.borrow_mut(py), value)
    }
}

impl<T: Clone> GilCell<T> {
    pub fn get(&self, py: Python<'_>) -> T {
        self.borrow(py).clone()
    }
}

impl<T> GilCell<Option<Py<T>>> {
    /// A new reference to the object held, if any.
    pub fn get_ref(&self, py: Python<'_>) -> Option<Py<T>> {
        self.borrow(py).as_ref().map(|o| o.clone_ref(py))
    }

    /// Store `value`, releasing the old reference after the borrow ends.
    pub fn set(&self, py: Python<'_>, value: Option<Py<T>>) {
        drop(self.replace(py, value));
    }
}

/// Visit objects for `__traverse__` from pointers copied out of
/// [`GilCell`]s, after the borrows have ended.
///
/// A heap walk calls tp_traverse with its own visitproc, which may reenter
/// the object whose traverse is running (and borrow its cells mutably), so
/// no borrow may be held while visiting. Copying references (with an
/// incref) is not an option either: the GC's traverse must not change
/// reference counts.
pub fn visit_ptrs(visit: &pyo3::PyVisit<'_>, ptrs: impl IntoIterator<Item = *mut pyo3::ffi::PyObject>) -> Result<(), pyo3::PyTraverseError> {
    for p in ptrs {
        if !p.is_null() {
            // SAFETY: `Py` is a transparent wrapper of a non-null object
            // pointer; `p` was read from a live reference held by the
            // object being traversed, which keeps it alive for this call.
            let o: &Py<PyAny> = unsafe { &*(&p as *const *mut pyo3::ffi::PyObject).cast::<Py<PyAny>>() };
            visit.call(o)?;
        }
    }
    Ok(())
}

/// The pointer of an optional reference (NULL for None), for [`visit_ptrs`].
pub fn opt_ptr<T>(o: &Option<Py<T>>) -> *mut pyo3::ffi::PyObject {
    o.as_ref().map_or(std::ptr::null_mut(), |o| o.as_ptr())
}
