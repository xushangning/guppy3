//! Horizon (from src/heapy/horizon.c): the set of objects alive when the
//! horizon was made; `news` gives those created since. Deallocation
//! tracking (the PyRefTracer callback) and the type object are still in C.

use std::ffi::c_int;
use std::ptr::{null, null_mut};
use std::sync::atomic::{fence, Ordering};

use pyo3_ffi as py;
use pyo3_ffi::{PyObject, PyTypeObject};

use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::util::Owned;

type Tracer = unsafe extern "C" fn(*mut PyObject, PyRefTracerEvent, *mut std::ffi::c_void) -> c_int;

/// Holds a PyMutex (PyMutex_Lock / PyMutex_Unlock) until dropped.
struct MutexGuard(*mut PyMutex);

impl MutexGuard {
    unsafe fn lock(m: *mut PyMutex) -> Self {
        _PyMutex_Lock(m);
        MutexGuard(m)
    }
}

impl Drop for MutexGuard {
    fn drop(&mut self) {
        unsafe { _PyMutex_Unlock(self.0) };
    }
}

/// RM_LOCK(): protects the horizon registry and the horizons' node sets.
unsafe fn rm_lock() -> MutexGuard {
    MutexGuard::lock(&raw mut rm_mutex)
}

/// `Horizon(X)`: tp_new.
#[cfg_attr(ported = "horizon_new", no_mangle)]
pub unsafe extern "C" fn horizon_new(type_: *mut PyTypeObject, args: *mut PyObject, kwds: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms: *mut HeapycState = NyType_AssertModuleState(type_, &raw mut heapyc_def).cast();
        let mut x: *mut PyObject = null_mut();
        let kwlist = [c"X".as_ptr(), null()];
        if py::PyArg_ParseTupleAndKeywords(
            args,
            kwds,
            c"O:Horizon.__new__".as_ptr(),
            kwlist.as_ptr(),
            &mut x as *mut *mut PyObject,
        ) == 0
        {
            return null_mut();
        }
        // Keep the objects alive until the horizon is installed.
        let mat = iterable_materialize(ms, x);
        if mat.is_null() {
            return null_mut();
        }
        let _mat = Owned(mat);
        let alloc = (*type_).tp_alloc.expect("Horizon type without tp_alloc");
        let hz = alloc(type_, 1).cast::<NyHorizonObject>();
        if hz.is_null() {
            return null_mut();
        }
        let fail = |hz: *mut NyHorizonObject| {
            py::Py_DECREF(hz.cast());
            null_mut()
        };
        (*hz).hs = NyMutNodeSet_NewFlags((*(*ms).nodeset_exports).ms, 0); // not NS_HOLDOBJECTS
        if (*hz).hs.is_null() {
            return fail(hz);
        }
        if iterable_iterate(ms, mat, as_visitproc!(horizon_update_trav, NyHorizonObject), hz.cast()) == -1
            || horizon_update_trav(hz.cast(), hz) == -1
        {
            return fail(hz);
        }

        let _tracer = MutexGuard::lock(&raw mut tracer_mutex);
        let should_install = {
            let _rm = rm_lock();
            let first = rm.horizons.is_null();
            (*hz).next = rm.horizons;
            rm.horizons = hz;
            (*hz).installed = true;
            first
        };
        if should_install {
            // Publish the list before installing the tracer, which may read
            // it on another thread.
            fence(Ordering::Release);
            if horizon_install() == -1 {
                drop(_tracer);
                return fail(hz);
            }
        }
        hz.cast()
    })
}
check_sig!(horizon_new: unsafe extern "C" fn(*mut PyTypeObject, *mut PyObject, *mut PyObject) -> *mut PyObject);

#[repr(C)]
struct NewsTravArg {
    rg: *mut NyHorizonObject,
    result: *mut NyNodeSetObject,
}

unsafe extern "C" fn horizon_news_trav(obj: *mut PyObject, ta: *mut NewsTravArg) -> c_int {
    let ta = &*ta;
    let hasobj = {
        let _rm = rm_lock();
        NyNodeSet_hasobj((*ta.rg).hs, obj)
    };
    match hasobj {
        -1 => -1,
        0 => {
            if NyNodeSet_setobj(ta.result, obj) == -1 {
                -1
            } else {
                0
            }
        }
        _ => 0,
    }
}

/// `H.news(X) -> NodeSet`: the objects in X not in the horizon.
#[cfg_attr(ported = "horizon_news", no_mangle)]
pub unsafe extern "C" fn horizon_news(self_: *mut NyHorizonObject, arg: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms: *mut HeapycState = NyType_AssertModuleState(py::Py_TYPE(self_.cast()), &raw mut heapyc_def).cast();
        let ours: Tracer = horizon_tracer;
        if PyRefTracer_GetTracer(null_mut()).map(|f| f as usize) != Some(ours as usize) {
            py::PyErr_SetString(py::PyExc_RuntimeError, c"PyRefTracer was replaced".as_ptr());
            return null_mut();
        }
        let mat = iterable_materialize(ms, arg);
        if mat.is_null() {
            return null_mut();
        }
        let _mat = Owned(mat);
        let mut ta = NewsTravArg { rg: self_, result: NyMutNodeSet_New((*(*ms).nodeset_exports).ms) };
        if ta.result.is_null() {
            return null_mut();
        }
        if iterable_iterate(ms, mat, as_visitproc!(horizon_news_trav, NewsTravArg), (&raw mut ta).cast()) == -1 {
            py::Py_DECREF(ta.result.cast());
            return null_mut();
        }
        ta.result.cast()
    })
}
check_sig!(horizon_news: unsafe extern "C" fn(*mut NyHorizonObject, *mut PyObject) -> *mut PyObject);
