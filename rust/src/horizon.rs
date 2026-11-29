//! Horizon (from src/heapy/horizon.c): the set of objects alive when the
//! horizon was made; `news` gives those created since. Deallocation
//! tracking (the PyRefTracer callback) and the type object are still in C.

use std::ffi::c_int;
use std::ptr::{null, null_mut};
use std::sync::atomic::{fence, Ordering};

use pyo3::ffi as py;
use pyo3::ffi::{PyObject, PyTypeObject};

use crate::ffi::*;
#[allow(unused_imports)]
use crate::sets::NyMutNodeSet_New;
#[allow(unused_imports)]
use crate::sets::NyMutNodeSet_NewFlags;
#[allow(unused_imports)]
use crate::sets::NyNodeSet_clrobj;
#[allow(unused_imports)]
use crate::sets::NyNodeSet_hasobj;
#[allow(unused_imports)]
use crate::sets::NyNodeSet_setobj;
#[allow(unused_imports)]
use crate::iterate::iterable_iterate;
#[allow(unused_imports)]
use crate::iterate::iterable_materialize;
#[allow(unused_imports)]
use crate::data::rm;
#[allow(unused_imports)]
use crate::data::rm_mutex;
#[allow(unused_imports)]
use crate::data::tracer_mutex;
use crate::guard::ffi_guard;
use crate::util::Owned;

/// A Horizon object; all live ones form a list headed by `rm.horizons`.
#[repr(C)]
pub struct NyHorizonObject {
    ob_base: PyObject,
    pub next: *mut NyHorizonObject,
    pub hs: *mut NyNodeSetObject,
    pub installed: bool,
}

/// The registry of horizons (horizon.c's `rm`).
#[repr(C)]
pub struct NyHorizonRegistry {
    pub horizons: *mut NyHorizonObject,
}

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
pub unsafe extern "C" fn horizon_new(type_: *mut PyTypeObject, args: *mut PyObject, kwds: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms: *mut HeapycState = crate::util::type_state(type_);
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
pub unsafe extern "C" fn horizon_news(self_: *mut NyHorizonObject, arg: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms: *mut HeapycState = crate::util::type_state(py::Py_TYPE(self_.cast()));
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

// ---- deallocation tracking (PyRefTracer) ------------------------------------

/// Forget a deallocated object in every horizon.
unsafe fn horizon_on_dealloc(v: *mut PyObject) {
    let saved = py::PyErr_GetRaisedException();
    {
        let _rm = rm_lock();
        // Read the list after Python found this tracer in its global state.
        fence(Ordering::Acquire);
        let mut r = rm.horizons;
        while !r.is_null() {
            if NyNodeSet_clrobj((*r).hs, v) == -1 {
                py::Py_FatalError(c"could not clear object in nodeset".as_ptr());
            }
            r = (*r).next;
        }
    }
    py::PyErr_SetRaisedException(saved);
}

/// The PyRefTracer callback installed while any horizon exists.
pub unsafe extern "C" fn horizon_tracer(v: *mut PyObject, event: PyRefTracerEvent, _data: *mut std::ffi::c_void) -> c_int {
    if event == PyRefTracerEvent_PyRefTracer_DESTROY {
        horizon_on_dealloc(v);
    }
    0
}

/// Install the tracer (with tracer_mutex held). Fails if another tracer is
/// installed (racy against other tracers: there is no lock to take).
pub unsafe extern "C" fn horizon_install() -> c_int {
    if PyRefTracer_GetTracer(null_mut()).is_some() {
        py::PyErr_SetString(py::PyExc_RuntimeError, c"PyRefTracer busy".as_ptr());
        return -1;
    }
    PyRefTracer_SetTracer(Some(horizon_tracer), null_mut())
}

unsafe fn horizon_uninstall() {
    let ours: Tracer = horizon_tracer;
    if PyRefTracer_GetTracer(null_mut()).map(|f| f as usize) != Some(ours as usize) {
        return;
    }
    if PyRefTracer_SetTracer(None, null_mut()) == -1 {
        py::Py_FatalError(c"PyRefTracer_SetTracer errored".as_ptr());
    }
}

/// Unlink a horizon; uninstall the tracer when it was the last one.
unsafe fn horizon_remove(v: *mut NyHorizonObject) {
    let _tracer = MutexGuard::lock(&raw mut tracer_mutex);
    let should_uninstall = {
        let _rm = rm_lock();
        let mut p: *mut *mut NyHorizonObject = &raw mut rm.horizons;
        while *p != v {
            if (*p).is_null() {
                py::Py_FatalError(c"no such horizon found".as_ptr());
            }
            p = &raw mut (**p).next;
        }
        *p = (*v).next;
        rm.horizons.is_null()
    };
    if should_uninstall {
        horizon_uninstall();
    }
}

pub unsafe extern "C" fn horizon_dealloc(v: *mut NyHorizonObject) {
    let tp = py::Py_TYPE(v.cast());
    if (*v).installed {
        horizon_remove(v);
    }
    py::Py_XDECREF(std::mem::replace(&mut (*v).hs, null_mut()).cast());
    ((*tp).tp_free.expect("Horizon type without tp_free"))(v.cast());
    py::Py_DECREF(tp.cast());
}

/// Add obj to the horizon's set (visit callback for its construction).
pub unsafe extern "C" fn horizon_update_trav(obj: *mut PyObject, ta: *mut NyHorizonObject) -> c_int {
    if NyNodeSet_setobj((*ta).hs, obj) == -1 {
        -1
    } else {
        0
    }
}
