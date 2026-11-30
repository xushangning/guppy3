//! RootState (src/heapy/rootstate.c): the interpreter and thread states as
//! the root of the heap.

use pyo3::exceptions::{PyAttributeError, PyTypeError};
use pyo3::ffi::PyObject;
use pyo3::prelude::*;
use pyo3::types::PyString;

use crate::ffi::*;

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
        // SAFETY: the mutex this guard locked.
        unsafe { _PyMutex_Unlock(self.0) };
    }
}

// ---------------------------------------------------------------------------
// RootState: the interpreter and thread states as the root of the heap.
// Attribute names are i<interp>_<field> and i<interp>_t<thread id>_<field>
// (or _f<frame number from the bottom>). One field table serves relate,
// traverse, getattr and __dir__, which C wrote out four times.
// ---------------------------------------------------------------------------

use std::ffi::c_int;
use std::mem::offset_of;

use pyo3::ffi as py;

use crate::internals::{adjusted, gil_adj, interp_adj};
use crate::util::py_str;

/// A named PyObject* field of the interpreter or a thread state, and
/// whether heap traversal goes through it.
struct Field {
    name: &'static str,
    ptr: *mut *mut PyObject,
    traverse: bool,
}

/// The interpreter-state fields heapy shows, at their run-time locations.
unsafe fn interp_fields(is: *mut _is) -> Vec<Field> {
    #[allow(clippy::deref_addrof)] // a reference into a static mut, without the static_mut_refs lint
    let dbg = &(*(&raw const _PyRuntime)).debug_offsets.interpreter_state;
    let imports_adj = interp_adj(offset_of!(_is, imports) + offset_of!(_import_state, modules), dbg.imports_modules);
    let sysdict_adj = interp_adj(offset_of!(_is, sysdict), dbg.sysdict);
    let builtins_adj = interp_adj(offset_of!(_is, builtins), dbg.builtins);
    let gil = gil_adj();
    let f = |name, p: *mut *mut PyObject, adj: isize, traverse| Field { name, ptr: adjusted(p, adj), traverse };
    let i = &mut *is;
    vec![
        f("modules", &raw mut i.imports.modules, imports_adj, true),
        // Not traversed: on the same level as modules, it would make path
        // finding report an extra path.
        f("modules_by_index", &raw mut i.imports.modules_by_index, imports_adj, false),
        f("importlib", &raw mut i.imports.importlib, imports_adj, true),
        f("import_func", &raw mut i.imports.import_func, imports_adj, true),
        f("sysdict", &raw mut i.sysdict, sysdict_adj, true),
        f("builtins", &raw mut i.builtins, builtins_adj, true),
        f("codec_search_path", &raw mut i.codecs.search_path, gil, true),
        f("codec_search_cache", &raw mut i.codecs.search_cache, gil, true),
        f("codec_error_registry", &raw mut i.codecs.error_registry, gil, true),
        f("dict", &raw mut i.dict, gil, true),
        f("sysdict_copy", &raw mut i.sysdict_copy, gil, true),
        f("builtins_copy", &raw mut i.builtins_copy, gil, true),
        f("before_forkers", &raw mut i.before_forkers, gil, true),
        f("after_forkers_parent", &raw mut i.after_forkers_parent, gil, true),
        f("after_forkers_child", &raw mut i.after_forkers_child, gil, true),
        f("audit_hooks", &raw mut i.audit_hooks, gil + crate::internals::qsbr_adj(), true),
    ]
}

/// The thread-state fields heapy shows.
unsafe fn thread_fields(ts: *mut _ts) -> Vec<Field> {
    let t = &mut *ts;
    let f = |name, ptr: *mut *mut PyObject| Field { name, ptr, traverse: true };
    vec![
        f("c_profileobj", &raw mut t.c_profileobj),
        f("c_traceobj", &raw mut t.c_traceobj),
        f("current_exception", &raw mut t.current_exception),
        f("exc_value", &raw mut t.exc_state.exc_value),
        f("dict", &raw mut t.dict),
        f("async_exc", &raw mut t.async_exc),
        f("async_gen_firstiter", &raw mut t.async_gen_firstiter),
        f("async_gen_finalizer", &raw mut t.async_gen_finalizer),
        f("context", &raw mut t.context),
        f("current_executor", (&raw mut t.current_executor).cast()),
        f("threading_local_key", &raw mut t.threading_local_key),
    ]
}

/// The current interpreter (the only one heapy inspects) and its number:
/// interpreters are numbered from the end of the list.
unsafe fn current_interp() -> Option<(*mut _is, usize)> {
    let mut list = Vec::new();
    let mut is = py::PyInterpreterState_Head();
    while !is.is_null() {
        list.push(is);
        is = py::PyInterpreterState_Next(is);
    }
    let cur = py::PyInterpreterState_Get();
    let n = list.len();
    list.iter().position(|&i| i == cur).map(|pos| (cur.cast::<_is>(), n - pos - 1))
}

unsafe fn threads(is: *mut _is) -> Vec<*mut _ts> {
    let mut v = Vec::new();
    let mut ts = py::PyInterpreterState_ThreadHead(is.cast());
    while !ts.is_null() {
        v.push(ts.cast::<_ts>());
        ts = py::PyThreadState_Next(ts);
    }
    v
}

/// The frames of a thread, innermost first (new references).
unsafe fn frames(ts: *mut _ts) -> Vec<crate::util::Owned> {
    let mut v = Vec::new();
    let mut frame = py::PyThreadState_GetFrame(ts.cast());
    while !frame.is_null() {
        let next = py::PyFrame_GetBack(frame);
        v.push(crate::util::Owned(frame.cast()));
        frame = next;
    }
    v
}

unsafe fn report(r: *mut NyHeapRelate, name: String) -> bool {
    ((*r).visit.expect("NULL relate visit"))(NYHR_ATTRIBUTE, py_str(&name), r) != 0
}

/// How the root state refers to r.tgt (with the HEAD lock held).
pub unsafe extern "C" fn rootstate_relate_unlocked(r: *mut NyHeapRelate) -> c_int {
    let py = pyo3::Python::assume_attached();
    let hv = crate::heapview::HeapView::from_ptr(py, (*r).hv);
    let tgt = (*r).tgt;
    let bts = py::PyThreadState_Get().cast::<_ts>();
    let is_frame = py::PyFrame_Check(tgt) != 0;
    let Some((is, isno)) = current_interp() else { return 0 };
    for f in interp_fields(is) {
        if *f.ptr == tgt && report(r, format!("i{isno}_{}", f.name)) {
            return 1;
        }
    }
    for ts in threads(is) {
        let tid = (*ts).thread_id;
        let limit = hv.get().limitframe_ptr(py);
        if (ts == bts && tgt == limit) || (limit.is_null() && is_frame) {
            let fr = frames(ts);
            if let Some(pos) = fr.iter().position(|f| f.0 == tgt) {
                let frameno = fr.len() - pos - 1; // numbered from the bottom
                if report(r, format!("i{isno}_t{tid}_f{frameno}")) {
                    return 1;
                }
            }
        }
        for f in thread_fields(ts) {
            if *f.ptr == tgt && report(r, format!("i{isno}_t{tid}_{}", f.name)) {
                return 1;
            }
        }
    }
    0
}

pub unsafe extern "C" fn rootstate_relate(r: *mut NyHeapRelate) -> c_int {
    let _lock = HeadLock::acquire();
    rootstate_relate_unlocked(r)
}

/// Visit the interpreter and thread fields, and each thread's current
/// frame (or the view's limitframe for the calling thread).
pub unsafe extern "C" fn rootstate_traverse_unlocked(ta: *mut NyHeapTraverse) -> c_int {
    let (visit, arg) = ((*ta).visit, (*ta).arg);
    let py = pyo3::Python::assume_attached();
    let hv = crate::heapview::HeapView::from_ptr(py, (*ta).hv);
    let bts = py::PyThreadState_Get();
    let mut is = py::PyInterpreterState_Head();
    while !is.is_null() {
        let this = is;
        is = py::PyInterpreterState_Next(is);
        if (hv.get().is_hiding_calling_interpreter(py) && this.cast() == (*bts.cast::<_ts>()).interp)
            || this != py::PyInterpreterState_Get()
        {
            continue;
        }
        for f in interp_fields(this.cast()) {
            if f.traverse {
                visit!(visit, arg, *f.ptr);
            }
        }
        for ts in threads(this.cast()) {
            let limit = hv.get().limitframe_ptr(py);
            if ts.cast() == bts && !limit.is_null() {
                visit!(visit, arg, limit);
            } else if limit.is_null() {
                let frame = crate::util::Owned(py::PyThreadState_GetFrame(ts.cast()).cast());
                visit!(visit, arg, frame.0);
            }
            for f in thread_fields(ts) {
                visit!(visit, arg, *f.ptr);
            }
        }
    }
    0
}

pub unsafe extern "C" fn rootstate_traverse(ta: *mut NyHeapTraverse) -> c_int {
    let _lock = HeadLock::acquire();
    rootstate_traverse_unlocked(ta)
}

/// The value of a field as an attribute (None if NULL), like PyMember_GetOne.
///
/// # Safety
/// `ptr` must point to a field of a live interpreter or thread state.
unsafe fn field_value(py: Python<'_>, ptr: *mut *mut PyObject) -> Py<PyAny> {
    // SAFETY: per the contract.
    unsafe { Borrowed::from_ptr_or_opt(py, *ptr) }.map_or_else(|| py.None(), |v| v.to_owned().unbind())
}

/// Split "<prefix><number>_<rest>" into (number, rest).
fn split_numbered(s: &str, prefix: char) -> Option<(u64, &str)> {
    let s = s.strip_prefix(prefix)?;
    let end = s.find(|c: char| !c.is_ascii_digit())?;
    let n = s[..end].parse().ok()?;
    Some((n, s[end..].strip_prefix('_')?))
}

/// The attribute `name` (with the HEAD lock held).
///
/// # Safety
/// The GIL and the HEAD lock must be held.
unsafe fn getattr_unlocked(py: Python<'_>, name: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let s = name.cast::<PyString>().map_err(|_| PyTypeError::new_err("bad argument type for built-in operation"))?.to_str()?;
    let Some((ino, rest)) = split_numbered(s, 'i') else {
        return Err(PyAttributeError::new_err(format!("root state has no attribute {}", name.repr()?)));
    };
    // SAFETY: per the contract (the lock keeps the lists stable).
    unsafe {
        let Some((is, _)) = current_interp().filter(|&(_, n)| n as u64 == ino) else {
            return Err(PyAttributeError::new_err("no such interpreter state number"));
        };
        if let Some((tno, rest)) = split_numbered(rest, 't') {
            let Some(ts) = threads(is).into_iter().find(|&ts| (*ts).thread_id == tno) else {
                return Err(PyAttributeError::new_err("no such thread state number"));
            };
            if let Some(frameno) = rest.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()) {
                let fr = frames(ts);
                return match fr.len().checked_sub(frameno + 1).and_then(|pos| fr.get(pos)) {
                    Some(f) => Ok(Borrowed::from_ptr(py, f.0).to_owned().unbind()),
                    None => Err(PyAttributeError::new_err(format!("thread state has no frame numbered {frameno} from bottom"))),
                };
            }
            return match thread_fields(ts).into_iter().find(|f| f.name == rest) {
                Some(f) => Ok(field_value(py, f.ptr)),
                None => Err(PyAttributeError::new_err(format!("thread state has no attribute '{rest}'"))),
            };
        }
        match interp_fields(is).into_iter().find(|f| f.name == rest) {
            Some(f) => Ok(field_value(py, f.ptr)),
            None => Err(PyAttributeError::new_err(format!("interpreter state has no attribute '{rest}'"))),
        }
    }
}

/// The attribute names (with the HEAD lock held).
///
/// # Safety
/// As [`getattr_unlocked`].
unsafe fn dir_unlocked() -> Vec<String> {
    let mut names = Vec::new();
    // SAFETY: per the contract.
    unsafe {
        if let Some((is, isno)) = current_interp() {
            names.extend(interp_fields(is).iter().map(|f| format!("i{isno}_{}", f.name)));
            for ts in threads(is) {
                let tid = (*ts).thread_id;
                names.extend(thread_fields(ts).iter().map(|f| format!("i{isno}_t{tid}_{}", f.name)));
                names.extend((0..frames(ts).len()).map(|n| format!("i{isno}_t{tid}_f{n}")));
            }
        }
    }
    names
}

#[pyclass(module = "guppy.heapy.heapyc", name = "RootStateType", frozen, immutable_type)]
/// The type of an object with special functionality that gives access to
/// internals of the Python interpreter and thread structures.  It is used
/// as a top level root when traversing the heap to to make sure to find
/// some special objects that may otherwise be hidden.
///
/// There are no references from the RootState object to the special
/// objects. But the heap traversal and related functions defined for
/// RootStateType look into the Python interpreter and thread structures.
/// The visibility is controlled by options set in the HeapView object
/// which is passed to the traversal function. This makes it possible to
/// hide an interpreter and/or some frames referring to system objects
/// that should not be traversed. (See the attributes
/// 'is_hiding_calling_interpreter' and 'limitframe' in HeapView.)
///
/// The objects found in interpreter and thread structures are related to
/// the RootState object via attributes with special names. These names
/// have a special form which will be described below. The name starts
/// with either an interpreter designator or a thread designator.  It is
/// then followed by the name of a member in the corresponding interpreter
/// or thread structure. These names are the same as the names of the
/// members in the C structures defining them. Some of the names may be
/// dependent on the Python interpreter version used.
///
/// The attribute names are used for two purposes:
///
/// o To be the name used in the result of the 'relate' operation between
///   the RootState object and some object that is referred to via an
///   internal Python interpreter or thread structure.
///
/// o To be used as attribute names when selecting objects
///   from the RootState object. This may be used to get at such
///   an object knowing only its attribute name.
///
///
/// An attribute name is of one of the following three forms.
///
///     i<interpreter number>_<interpreter attribute>
///
///     i<interpreter number>_t<thread number>_<thread attribute>
///
///     i<interpreter number>_t<thread number>_f<frame number>
///
/// <interpreter number>
///
/// The interpreter number identifies a particular interpreter structure.
/// Often there is only one interpreter used, in which case the number is
/// 0. It is possible to use more than one interpreter. The interpreters
/// are then numbered from 0 and up in the order they were started. [This
/// applies as long as no interpreter is terminated while there is still a
/// newer interpreter running. Then the newer interpreters will be
/// renumbered. If this is found to be a problem, a solution may be
/// devised for a newer release.]
///
/// <interpreter attribute>
///
/// The interpreter attribute is a member with PyObject pointer type
/// in the PyInterpreterState structure and can be, but not limited to,
/// one of the following:
///
///     modules
///     sysdict
///     builtins
///     codec_search_path
///     codec_search_cache
///     codec_error_registry
///
/// <thread number>
///
/// The thread numbers are taken from the thread identity number assigned
/// by Python. [ In older versions without thread identity numbers the hex
/// address will be used.]
///
/// <thread attribute>
///
/// The thread attribute is a member with PyObject pointer type
/// in the PyThreadState structure and can be, but not limited to,
/// one of the following:
///
///     c_profileobj
///     c_traceobj
///     curexc_type
///     curexc_value
///     curexc_traceback
///     exc_type
///     exc_value
///     exc_traceback
///     dict
///     async_exc
///
/// <frame number>
///
/// The frame list is treated specially. The frame list is continually
/// changed and the object that the frame member points to is not valid
/// for long enough to be useful. Therefore frames are referred to by a
/// special designator using the format shown above with a frame
/// number. The frame number is the number of the frame starting from 0
/// but counting in the reversed order of the frame list. Thus the first
/// started frame is 0, and in general the most recent frame has a number
/// that is the number of frames it has before it in call order.
pub struct RootState;

#[pymethods]
impl RootState {
    /// Always the module's single instance.
    #[new]
    #[pyo3(signature = (*_args, **_kwds), text_signature = None)]
    fn py_new(py: Python<'_>, _args: &Bound<'_, pyo3::types::PyTuple>, _kwds: Option<&Bound<'_, pyo3::types::PyDict>>) -> Py<RootState> {
        // SAFETY: set at module init, before the type can be called.
        root_state(py).expect("RootState is created at module init").clone().unbind()
    }

    /// Every attribute comes from the interpreter and thread states; the
    /// root state has no ordinary ones.
    fn __getattribute__(&self, name: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        // SAFETY: the GIL is held; the lock is held for the lookup.
        unsafe {
            let _lock = HeadLock::acquire();
            getattr_unlocked(name.py(), name)
        }
    }

    #[pyo3(text_signature = "($self, /)")]
    /// Specialized __dir__ implementation for rootstate.
    fn __dir__(&self) -> Vec<String> {
        // SAFETY: as above.
        unsafe {
            let _lock = HeadLock::acquire();
            dir_unlocked()
        }
    }

    fn __repr__(&self) -> &'static str {
        "RootState"
    }
}

static ROOT_STATE: pyo3::sync::PyOnceLock<Py<RootState>> = pyo3::sync::PyOnceLock::new();

/// The single RootState instance.
pub fn root_state(py: Python<'_>) -> PyResult<&Bound<'_, RootState>> {
    ROOT_STATE.get_or_try_init(py, || Py::new(py, RootState)).map(|r| r.bind(py))
}
