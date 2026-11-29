//! RootState (from src/heapy/rootstate.c).

use pyo3_ffi::{PyObject, PyTypeObject};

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

/// tp_new of RootState: always the module's single instance.
#[cfg_attr(ported = "rootstate_new", no_mangle)]
pub unsafe extern "C" fn rootstate_new(subtype: *mut PyTypeObject, _args: *mut PyObject, _kwds: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms: *mut HeapycState = NyType_AssertModuleState(subtype, &raw mut heapyc_def).cast();
        pyo3_ffi::Py_NewRef((*ms).RootState)
    })
}
check_sig!(rootstate_new: unsafe extern "C" fn(*mut PyTypeObject, *mut PyObject, *mut PyObject) -> *mut PyObject);

/// `RootState.__dir__()`
#[cfg_attr(ported = "rootstate_dir", no_mangle)]
pub unsafe extern "C" fn rootstate_dir(self_: *mut PyObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let _lock = HeadLock::acquire();
        rootstate_dir_unlocked(self_, args)
    })
}
check_sig!(rootstate_dir: unsafe extern "C" fn(*mut PyObject, *mut PyObject) -> *mut PyObject);
