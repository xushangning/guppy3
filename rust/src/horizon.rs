//! Horizon (src/heapy/horizon.c): the set of objects alive when the horizon
//! was made; `news` gives those created since. A PyRefTracer callback,
//! installed while any horizon exists, forgets objects as they die.

use std::ffi::c_int;
use std::sync::Mutex;

use pyo3::exceptions::PyRuntimeError;
use pyo3::ffi as py;
use pyo3::ffi::PyObject;
use pyo3::prelude::*;

use crate::ffi::{NyNodeSetObject, PyRefTracerEvent, PyRefTracerEvent_PyRefTracer_DESTROY, PyRefTracer_GetTracer, PyRefTracer_SetTracer};
use crate::iterate::{for_each_item, materialize};
use crate::sets::{clear_raw, NodeSet};
use crate::visit::CONTINUE;

/// The node sets of the live horizons, which the tracer updates. The sets
/// are owned by their Horizon, which removes its entry before releasing it.
struct Registry(Vec<*mut NyNodeSetObject>);

// SAFETY: the pointers are only used with the GIL held.
unsafe impl Send for Registry {}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry(Vec::new()));

fn registry() -> std::sync::MutexGuard<'static, Registry> {
    // A panic while locked leaves the list consistent (pushes and removes
    // are single operations), so a poisoned lock is still usable.
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner())
}

type Tracer = unsafe extern "C" fn(*mut PyObject, PyRefTracerEvent, *mut std::ffi::c_void) -> c_int;

fn tracer_is_ours() -> bool {
    let ours: Tracer = horizon_tracer;
    // SAFETY: reads the interpreter's tracer setting.
    unsafe { PyRefTracer_GetTracer(std::ptr::null_mut()) }.map(|f| f as usize) == Some(ours as usize)
}

/// The PyRefTracer callback: forget a deallocated object in every horizon.
/// It must not run Python code or touch reference counts.
unsafe extern "C" fn horizon_tracer(v: *mut PyObject, event: PyRefTracerEvent, _data: *mut std::ffi::c_void) -> c_int {
    if event == PyRefTracerEvent_PyRefTracer_DESTROY {
        // SAFETY: called by CPython with the GIL held; the sets are live.
        unsafe {
            let saved = py::PyErr_GetRaisedException();
            for &hs in &registry().0 {
                if clear_raw(hs, v) == -1 {
                    py::Py_FatalError(c"could not clear object in nodeset".as_ptr());
                }
            }
            py::PyErr_SetRaisedException(saved);
        }
    }
    0
}

#[pyclass(module = "guppy.heapy.heapyc", name = "Horizon", frozen, immutable_type)]
// The exact C docstring (trailing newline, trailing spaces); `///` would not preserve it.
#[doc = "Horizon(X:iterable)\n\nCreate a new Horizon object from X. \n\nThe objects in X will be used to initialize a set of objects within\nthe Horizon object. There are no official references to these objects,\nbut as some of these objects become deallocated, they will be removed\nfrom the set of objects within the Horizon object. The objects within\nthe set of objects within the Horizon object can be compared to\nanother set of objects via the news() method. This can be used to see\nwhat objects have been allocated but not deallocated since the Horizon\nobject was created.\n"]
pub struct Horizon {
    /// The objects alive at creation, by address (not NS_HOLDOBJECTS: the
    /// set does not keep them alive).
    hs: Py<PyAny>,
}

#[pymethods]
impl Horizon {
    #[new]
    #[pyo3(signature = (X), text_signature = None)]
    #[allow(non_snake_case)]
    fn py_new(X: &Bound<'_, PyAny>) -> PyResult<Self> {
        let py = X.py();
        // Keep the objects alive until the horizon is installed.
        let mat = materialize(X)?;
        let hs = NodeSet::new_flags(py, 0)?;
        for_each_item(&mat, |obj| {
            hs.insert(&obj)?;
            CONTINUE
        })?;
        let hz = Horizon { hs: hs.into_any().unbind() };
        let mut reg = registry();
        if reg.0.is_empty() {
            // SAFETY: setting the interpreter's tracer with the GIL held.
            unsafe {
                if PyRefTracer_GetTracer(std::ptr::null_mut()).is_some() {
                    return Err(PyRuntimeError::new_err("PyRefTracer busy"));
                }
                if PyRefTracer_SetTracer(Some(horizon_tracer), std::ptr::null_mut()) == -1 {
                    return Err(PyErr::fetch(py));
                }
            }
        }
        reg.0.push(hz.hs.as_ptr().cast());
        Ok(hz)
    }

    #[pyo3(signature = (object, /), text_signature = "($self, object, /)")]
    // The exact C docstring (trailing newline); `///` would not preserve it.
    #[doc = "H.news(X:iterable) -> NodeSet\n\nReturn the set of objects in X that is not in the set of objects of H.\n\nIf H was created from the contents of the heap at a particular time,\nH.news(X) will return the set of objects in X that were allocated\nafter H was created.\n"]
    fn news<'py>(slf: &Bound<'py, Self>, object: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = object.py();
        if !tracer_is_ours() {
            return Err(PyRuntimeError::new_err("PyRefTracer was replaced"));
        }
        let mat = materialize(object)?;
        let result = NodeSet::new(py)?;
        let hs = slf.get().hs();
        for_each_item(&mat, |obj| {
            // The horizon itself counts as old (the C adds it to its set).
            if !obj.is(slf) && !hs.contains(&obj)? {
                result.insert(&obj)?;
            }
            CONTINUE
        })?;
        Ok(result.into_any())
    }
}

impl Horizon {
    fn hs(&self) -> NodeSet<'_> {
        // SAFETY: only called from methods, which hold the GIL.
        let py = unsafe { Python::assume_attached() };
        NodeSet::of(self.hs.bind(py)).expect("a node set")
    }
}

impl Drop for Horizon {
    /// Unregister; uninstall the tracer when this was the last horizon.
    fn drop(&mut self) {
        let mut reg = registry();
        let p: *mut NyNodeSetObject = self.hs.as_ptr().cast();
        match reg.0.iter().position(|&h| h == p) {
            Some(i) => {
                reg.0.swap_remove(i);
            }
            // SAFETY: aborting on a broken invariant, as the C does.
            None => unsafe { py::Py_FatalError(c"no such horizon found".as_ptr()) },
        }
        if reg.0.is_empty() && tracer_is_ours() {
            // SAFETY: as in py_new.
            if unsafe { PyRefTracer_SetTracer(None, std::ptr::null_mut()) } == -1 {
                // SAFETY: as above.
                unsafe { py::Py_FatalError(c"PyRefTracer_SetTracer errored".as_ptr()) };
            }
        }
    }
}
