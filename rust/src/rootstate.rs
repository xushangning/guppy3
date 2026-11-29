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

// ---------------------------------------------------------------------------
// RootState: the interpreter and thread states as the root of the heap.
// Attribute names are i<interp>_<field> and i<interp>_t<thread id>_<field>
// (or _f<frame number from the bottom>). One field table serves relate,
// traverse, getattr and __dir__, which C wrote out four times.
// ---------------------------------------------------------------------------

use std::ffi::{c_int, c_void, CStr, CString};
use std::mem::offset_of;
use std::ptr::null_mut;

use pyo3_ffi as py;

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
        f("audit_hooks", &raw mut i.audit_hooks, gil + heapy_py314_interp_qsbr_adj, true),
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

#[cfg_attr(ported = "rootstate_repr", no_mangle)]
pub unsafe extern "C" fn rootstate_repr(_op: *mut PyObject) -> *mut PyObject {
    py_str("RootState")
}
check_sig!(rootstate_repr: unsafe extern "C" fn(*mut PyObject) -> *mut PyObject);

#[cfg_attr(ported = "rootstate_dealloc", no_mangle)]
pub unsafe extern "C" fn rootstate_dealloc(arg: *mut c_void) {
    let tp = py::Py_TYPE(arg.cast());
    ((*tp).tp_free.expect("RootState type without tp_free"))(arg);
    py::Py_DECREF(tp.cast());
}
check_sig!(rootstate_dealloc: unsafe extern "C" fn(*mut c_void));

unsafe fn report(r: *mut NyHeapRelate, name: String) -> bool {
    ((*r).visit.expect("NULL relate visit"))(NYHR_ATTRIBUTE, py_str(&name), r) != 0
}

/// How the root state refers to r.tgt (with the HEAD lock held).
#[cfg_attr(ported = "rootstate_relate_unlocked", no_mangle)]
pub unsafe extern "C" fn rootstate_relate_unlocked(r: *mut NyHeapRelate) -> c_int {
    let hv = (*r).hv.cast::<NyHeapViewObject>();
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
        let limit = (*hv).limitframe;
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
check_sig!(rootstate_relate_unlocked: unsafe extern "C" fn(*mut NyHeapRelate) -> c_int);

#[cfg_attr(ported = "rootstate_relate", no_mangle)]
pub unsafe extern "C" fn rootstate_relate(r: *mut NyHeapRelate) -> c_int {
    let _lock = HeadLock::acquire();
    rootstate_relate_unlocked(r)
}
check_sig!(rootstate_relate: unsafe extern "C" fn(*mut NyHeapRelate) -> c_int);

/// Visit the interpreter and thread fields, and each thread's current
/// frame (or the view's limitframe for the calling thread).
#[cfg_attr(ported = "rootstate_traverse_unlocked", no_mangle)]
pub unsafe extern "C" fn rootstate_traverse_unlocked(ta: *mut NyHeapTraverse) -> c_int {
    let (visit, arg) = ((*ta).visit, (*ta).arg);
    let hv = (*ta).hv.cast::<NyHeapViewObject>();
    let bts = py::PyThreadState_Get();
    let mut is = py::PyInterpreterState_Head();
    while !is.is_null() {
        let this = is;
        is = py::PyInterpreterState_Next(is);
        if ((*hv).is_hiding_calling_interpreter != 0 && this.cast() == (*bts.cast::<_ts>()).interp)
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
            let limit = (*hv).limitframe;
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
check_sig!(rootstate_traverse_unlocked: unsafe extern "C" fn(*mut NyHeapTraverse) -> c_int);

#[cfg_attr(ported = "rootstate_traverse", no_mangle)]
pub unsafe extern "C" fn rootstate_traverse(ta: *mut NyHeapTraverse) -> c_int {
    let _lock = HeadLock::acquire();
    rootstate_traverse_unlocked(ta)
}
check_sig!(rootstate_traverse: unsafe extern "C" fn(*mut NyHeapTraverse) -> c_int);

unsafe fn attribute_error(msg: String) -> *mut PyObject {
    let msg = CString::new(msg).unwrap_or_default();
    py::PyErr_SetString(py::PyExc_AttributeError, msg.as_ptr());
    null_mut()
}

/// The value of a field as an attribute (None if NULL), like PyMember_GetOne.
unsafe fn field_value(ptr: *mut *mut PyObject) -> *mut PyObject {
    let v = *ptr;
    py::Py_NewRef(if v.is_null() { py::Py_None() } else { v })
}

/// Split "<prefix><number>_<rest>" into (number, rest).
fn split_numbered<'a>(s: &'a str, prefix: char) -> Option<(u64, &'a str)> {
    let s = s.strip_prefix(prefix)?;
    let end = s.find(|c: char| !c.is_ascii_digit())?;
    let n = s[..end].parse().ok()?;
    Some((n, s[end..].strip_prefix('_')?))
}

/// tp_getattro body (with the HEAD lock held).
#[cfg_attr(ported = "rootstate_getattr_unlocked", no_mangle)]
pub unsafe extern "C" fn rootstate_getattr_unlocked(_obj: *mut PyObject, name: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let s = py::PyUnicode_AsUTF8(name);
        if s.is_null() {
            return null_mut();
        }
        let s = CStr::from_ptr(s).to_string_lossy();
        let Some((ino, rest)) = split_numbered(&s, 'i') else {
            let repr = py::PyObject_Repr(name);
            let text = if repr.is_null() {
                py::PyErr_Clear();
                format!("'{s}'")
            } else {
                let t = CStr::from_ptr(py::PyUnicode_AsUTF8(repr)).to_string_lossy().into_owned();
                py::Py_DECREF(repr);
                t
            };
            return attribute_error(format!("root state has no attribute {text}"));
        };
        let Some((is, _)) = current_interp().filter(|&(_, n)| n as u64 == ino) else {
            return attribute_error("no such interpreter state number".into());
        };
        if let Some((tno, rest)) = split_numbered(rest, 't') {
            let Some(ts) = threads(is).into_iter().find(|&ts| (*ts).thread_id as u64 == tno) else {
                return attribute_error("no such thread state number".into());
            };
            if let Some(frameno) = rest.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()) {
                let fr = frames(ts);
                return match fr.len().checked_sub(frameno + 1).and_then(|pos| fr.get(pos)) {
                    Some(f) => py::Py_NewRef(f.0),
                    None => attribute_error(format!("thread state has no frame numbered {frameno} from bottom")),
                };
            }
            return match thread_fields(ts).into_iter().find(|f| f.name == rest) {
                Some(f) => field_value(f.ptr),
                None => attribute_error(format!("thread state has no attribute '{rest}'")),
            };
        }
        match interp_fields(is).into_iter().find(|f| f.name == rest) {
            Some(f) => field_value(f.ptr),
            None => attribute_error(format!("interpreter state has no attribute '{rest}'")),
        }
    })
}
check_sig!(rootstate_getattr_unlocked: unsafe extern "C" fn(*mut PyObject, *mut PyObject) -> *mut PyObject);

/// __dir__ body (with the HEAD lock held).
#[cfg_attr(ported = "rootstate_dir_unlocked", no_mangle)]
pub unsafe extern "C" fn rootstate_dir_unlocked(_self: *mut PyObject, _args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let list = py::PyList_New(0);
        if list.is_null() {
            return null_mut();
        }
        let mut names = Vec::new();
        if let Some((is, isno)) = current_interp() {
            names.extend(interp_fields(is).iter().map(|f| format!("i{isno}_{}", f.name)));
            for ts in threads(is) {
                let tid = (*ts).thread_id;
                names.extend(thread_fields(ts).iter().map(|f| format!("i{isno}_t{tid}_{}", f.name)));
                names.extend((0..frames(ts).len()).map(|n| format!("i{isno}_t{tid}_f{n}")));
            }
        }
        for n in names {
            let s = py_str(&n);
            if s.is_null() || py::PyList_Append(list, s) == -1 {
                py::Py_XDECREF(s);
                py::Py_DECREF(list);
                return null_mut();
            }
            py::Py_DECREF(s);
        }
        list
    })
}
check_sig!(rootstate_dir_unlocked: unsafe extern "C" fn(*mut PyObject, *mut PyObject) -> *mut PyObject);
