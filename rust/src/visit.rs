//! Rust closures as C `visitproc` callbacks.
//!
//! CPython's `tp_traverse`, setsc's iteration and the heap definitions all
//! call a `visitproc(obj, arg)` for each object. [`with_visitor`] passes a
//! closure there instead: one generic trampoline carries it through `arg`,
//! and errors and panics raised in the closure come back as Rust values.

use std::any::Any;
use std::ffi::{c_int, c_void};
use std::ops::ControlFlow;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};

use pyo3::ffi as py;
use pyo3::prelude::*;

/// What a visit closure returns: `Continue`, `Break` to stop the walk
/// early (not an error), or an error, which also stops it.
pub type Flow = PyResult<ControlFlow<()>>;

pub const CONTINUE: Flow = Ok(ControlFlow::Continue(()));
pub const BREAK: Flow = Ok(ControlFlow::Break(()));

/// The C `visitproc` signature.
pub type VisitProc = unsafe extern "C" fn(*mut py::PyObject, *mut c_void) -> c_int;

struct State<F> {
    f: F,
    error: Option<PyErr>,
    panic: Option<Box<dyn Any + Send>>,
    stopped: bool,
}

unsafe extern "C" fn trampoline<'py, F>(obj: *mut py::PyObject, arg: *mut c_void) -> c_int
where
    F: FnMut(Borrowed<'_, 'py, PyAny>) -> Flow,
{
    // SAFETY: `arg` is the `State<F>` that `with_visitor` passed along with
    // this function; it is live and not otherwise borrowed during the walk.
    let state = unsafe { &mut *arg.cast::<State<F>>() };
    // SAFETY: the GIL is held during the walk that called us, and `obj` is a
    // live object, borrowed for the duration of the call.
    let py: Python<'py> = unsafe { Python::assume_attached() };
    let obj = unsafe { Borrowed::from_ptr(py, obj) };
    match catch_unwind(AssertUnwindSafe(|| (state.f)(obj))) {
        Ok(Ok(ControlFlow::Continue(()))) => 0,
        Ok(Ok(ControlFlow::Break(()))) => {
            state.stopped = true;
            1
        }
        Ok(Err(e)) => {
            state.error = Some(e);
            -1
        }
        Err(p) => {
            state.panic = Some(p);
            -1
        }
    }
}

/// Call `walk(visit, arg)` with a `visitproc` that runs `f` on each object
/// visited. Returns Ok(true) if the walk ran to the end, Ok(false) if `f`
/// stopped it with `Break`, and the error if `f` or the walk itself failed
/// (a walk that returns non-zero without `f` asking means a C error, with
/// a Python exception set).
pub fn with_visitor<'py, F>(py: Python<'py>, f: F, walk: impl FnOnce(VisitProc, *mut c_void) -> c_int) -> PyResult<bool>
where
    F: FnMut(Borrowed<'_, 'py, PyAny>) -> Flow,
{
    let mut state = State { f, error: None, panic: None, stopped: false };
    let r = walk(trampoline::<F>, (&raw mut state).cast());
    if let Some(p) = state.panic {
        resume_unwind(p);
    }
    if let Some(e) = state.error {
        return Err(e);
    }
    if state.stopped {
        return Ok(false);
    }
    if r != 0 {
        return Err(PyErr::take(py).unwrap_or_else(|| {
            pyo3::exceptions::PySystemError::new_err("heap walk failed without setting an exception")
        }));
    }
    Ok(true)
}

/// Visit the objects `obj` refers to, by its type's `tp_traverse`.
pub fn traverse<'py>(obj: &Bound<'py, PyAny>, f: impl FnMut(Borrowed<'_, 'py, PyAny>) -> Flow) -> PyResult<bool> {
    // SAFETY: Py_TYPE of a live object.
    let Some(trav) = (unsafe { (*py::Py_TYPE(obj.as_ptr())).tp_traverse }) else {
        return Ok(true);
    };
    // SAFETY: calling the type's own traverse on one of its instances.
    with_visitor(obj.py(), f, |visit, arg| unsafe { trav(obj.as_ptr(), visit, arg) })
}
