//! RootState (from src/heapy/rootstate.c).

use pyo3_ffi::PyObject;

use crate::ffi::*;
use crate::guard::ffi_guard;

/// Holds `_PyRuntime.interpreters.mutex` (CPython's HEAD_LOCK) until dropped.
struct HeadLock(*mut PyMutex);

impl HeadLock {
    unsafe fn acquire() -> Self {
        let m = &raw mut _PyRuntime.interpreters.mutex;
        PyMutex_LockFlags(m, _PyLockFlags__Py_LOCK_DONT_DETACH);
        HeadLock(m)
    }
}

impl Drop for HeadLock {
    fn drop(&mut self) {
        unsafe { _PyMutex_Unlock(self.0) };
    }
}

/// tp_getattro of RootState. (NY_STOP_WORLD is a no-op on the GIL build.)
#[cfg_attr(ported = "rootstate_getattr", no_mangle)]
pub unsafe extern "C" fn rootstate_getattr(obj: *mut PyObject, name: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let _lock = HeadLock::acquire();
        rootstate_getattr_unlocked(obj, name)
    })
}
check_sig!(rootstate_getattr: unsafe extern "C" fn(*mut PyObject, *mut PyObject) -> *mut PyObject);
