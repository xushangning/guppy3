//! Heap definitions of builtin types (from src/heapy/stdtypes.c): how heapy
//! relates (names the references from src to tgt) and traverses them. The
//! NyStdTypes_HeapDef table itself is still C data pointing at these.

use std::ffi::c_int;
use std::ptr::null_mut;

use pyo3_ffi as py;
use pyo3_ffi::{PyObject, PyTypeObject};

use crate::ffi::*;
use crate::util::py_str;

type Relate = unsafe extern "C" fn(*mut NyHeapRelate) -> c_int;
type Traverse = unsafe extern "C" fn(*mut NyHeapTraverse) -> c_int;

/// Report a relation; true if the visitor says stop.
unsafe fn report(r: *mut NyHeapRelate, kind: u32, relator: *mut PyObject) -> bool {
    ((*r).visit.expect("NULL relate visit"))(kind, relator, r) != 0
}

/// GATTR: if `val` is the target, report it under `name`; return 1 if the
/// visitor says stop.
macro_rules! gattr {
    ($r:expr, $val:expr, $name:literal, $kind:expr) => {
        if ($val as *mut PyObject) == (*$r).tgt && report($r, $kind, py_str($name)) {
            return 1;
        }
    };
}

/// Report keys and values of `dict` that are the target: keys by their
/// position (kind `k`), values by their key (kind `v`).
#[cfg_attr(ported = "dict_relate_kv", no_mangle)]
pub unsafe extern "C" fn dict_relate_kv(r: *mut NyHeapRelate, dict: *mut PyObject, k: c_int, v: c_int) -> c_int {
    if dict.is_null() {
        return 0;
    }
    let (mut i, mut ix) = (0isize, 0isize);
    let (mut pk, mut pv) = (null_mut(), null_mut());
    while py::PyDict_Next(dict, &mut i, &mut pk, &mut pv) != 0 {
        if pk == (*r).tgt && report(r, k as u32, py::PyLong_FromSsize_t(ix)) {
            return 0;
        }
        if pv == (*r).tgt && report(r, v as u32, py::Py_NewRef(pk)) {
            return 0;
        }
        ix += 1;
    }
    0
}
check_sig!(dict_relate_kv: unsafe extern "C" fn(*mut NyHeapRelate, *mut PyObject, c_int, c_int) -> c_int);

#[cfg_attr(ported = "dict_relate", no_mangle)]
pub unsafe extern "C" fn dict_relate(r: *mut NyHeapRelate) -> c_int {
    dict_relate_kv(r, (*r).src, NYHR_INDEXKEY as c_int, NYHR_INDEXVAL as c_int)
}
check_sig!(dict_relate: Relate);

/// Dicts: hidden if they hold the view's _hiding_tag_; values are visited
/// explicitly since 3.13 no longer traverses instance-dict values.
#[cfg_attr(ported = "dict_traverse", no_mangle)]
pub unsafe extern "C" fn dict_traverse(ta: *mut NyHeapTraverse) -> c_int {
    let (v, visit, arg) = ((*ta).obj, (*ta).visit, (*ta).arg);
    match hv_is_dict_hidden((*ta).hv.cast(), v) {
        -1 => return -1,
        0 => {}
        _ => return 0,
    }
    let (mut i, mut pv) = (0isize, null_mut());
    while py::PyDict_Next(v, &mut i, null_mut(), &mut pv) != 0 {
        visit!(visit, arg, pv);
    }
    ((*py::Py_TYPE(v)).tp_traverse.expect("dict without tp_traverse"))(v, crate::util::visitproc_of(visit), arg)
}
check_sig!(dict_traverse: Traverse);

#[cfg_attr(ported = "dictproxy_relate", no_mangle)]
pub unsafe extern "C" fn dictproxy_relate(r: *mut NyHeapRelate) -> c_int {
    let mapping = (*(*r).src.cast::<mappingproxyobject>()).mapping;
    if mapping == (*r).tgt && report(r, NYHR_INTERATTR, py_str("mapping")) {
        return 1;
    }
    dict_relate_kv(r, mapping, NYHR_INDEXKEY as c_int, NYHR_INDEXVAL as c_int)
}
check_sig!(dictproxy_relate: Relate);

/// Report each index at which `items` holds the target.
unsafe fn relate_items(r: *mut NyHeapRelate, items: impl Iterator<Item = *mut PyObject>) -> c_int {
    for (i, o) in items.enumerate() {
        if o == (*r).tgt {
            let ix = py::PyLong_FromSsize_t(i as isize);
            if ix.is_null() {
                return -1;
            }
            if report(r, NYHR_INDEXVAL, ix) {
                return 0;
            }
        }
    }
    0
}

#[cfg_attr(ported = "list_relate", no_mangle)]
pub unsafe extern "C" fn list_relate(r: *mut NyHeapRelate) -> c_int {
    let src = (*r).src;
    relate_items(r, (0..py::PyList_Size(src)).map(|i| py::PyList_GET_ITEM(src, i)))
}
check_sig!(list_relate: Relate);

#[cfg_attr(ported = "tuple_relate", no_mangle)]
pub unsafe extern "C" fn tuple_relate(r: *mut NyHeapRelate) -> c_int {
    let src = (*r).src;
    relate_items(r, (0..py::PyTuple_Size(src)).map(|i| py::PyTuple_GetItem(src, i)))
}
check_sig!(tuple_relate: Relate);

#[cfg_attr(ported = "set_relate", no_mangle)]
pub unsafe extern "C" fn set_relate(r: *mut NyHeapRelate) -> c_int {
    let (mut pos, mut i) = (0isize, 0isize);
    let (mut key, mut hash) = (null_mut(), 0);
    while _PySet_NextEntry((*r).src, &mut pos, &mut key, &mut hash) != 0 {
        if key == (*r).tgt {
            report(r, NYHR_INSET, py::PyLong_FromSsize_t(i));
            return 0;
        }
        i += 1;
    }
    0
}
check_sig!(set_relate: Relate);

#[cfg_attr(ported = "function_relate", no_mangle)]
pub unsafe extern "C" fn function_relate(r: *mut NyHeapRelate) -> c_int {
    let v = &*(*r).src.cast::<PyFunctionObject>();
    gattr!(r, v.func_code, "__code__", NYHR_ATTRIBUTE);
    gattr!(r, v.func_globals, "__globals__", NYHR_ATTRIBUTE);
    gattr!(r, v.func_module, "__module__", NYHR_ATTRIBUTE);
    gattr!(r, v.func_defaults, "__defaults__", NYHR_ATTRIBUTE);
    gattr!(r, v.func_kwdefaults, "__kwdefaults__", NYHR_ATTRIBUTE);
    gattr!(r, v.func_doc, "__doc__", NYHR_ATTRIBUTE);
    gattr!(r, v.func_name, "__name__", NYHR_ATTRIBUTE);
    gattr!(r, v.func_dict, "__dict__", NYHR_ATTRIBUTE);
    gattr!(r, v.func_closure, "__closure__", NYHR_ATTRIBUTE);
    gattr!(r, v.func_annotations, "__annotations__", NYHR_ATTRIBUTE);
    gattr!(r, v.func_qualname, "__qualname__", NYHR_ATTRIBUTE);
    dict_relate_kv(r, v.func_dict, NYHR_HASATTR as c_int, NYHR_ATTRIBUTE as c_int)
}
check_sig!(function_relate: Relate);

#[cfg_attr(ported = "module_relate", no_mangle)]
pub unsafe extern "C" fn module_relate(r: *mut NyHeapRelate) -> c_int {
    let dct = py::PyModule_GetDict((*r).src);
    if dct == (*r).tgt && report(r, NYHR_ATTRIBUTE, py_str("__dict__")) {
        return 1;
    }
    dict_relate_kv(r, dct, NYHR_HASATTR as c_int, NYHR_ATTRIBUTE as c_int)
}
check_sig!(module_relate: Relate);

// ---- frames -------------------------------------------------------------------

/// The code object a frame runs, or NULL if it is not running code.
unsafe fn frame_code(iv: *mut _PyInterpreterFrame) -> *mut PyCodeObject {
    let co = PyStackRef_AsPyObjectBorrow((*iv).f_executable);
    if !co.is_null() && py::PyCode_Check(co) != 0 {
        co.cast()
    } else {
        null_mut()
    }
}

unsafe fn localsplus(iv: *mut _PyInterpreterFrame) -> *mut _PyStackRef {
    (*iv).localsplus.as_mut_ptr()
}

#[cfg_attr(ported = "frame_relate", no_mangle)]
pub unsafe extern "C" fn frame_relate(r: *mut NyHeapRelate) -> c_int {
    let v = (*r).src.cast::<PyFrameObject>();
    let iv = (*v).f_frame;
    let executable = PyStackRef_AsPyObjectBorrow((*iv).f_executable);
    let co = frame_code(iv);
    // 3.11+ only holds f_back when the frame is owned by the frame object.
    let next_frame = py::PyFrame_GetBack(v.cast());
    let is_back = next_frame.cast() == (*r).tgt;
    py::Py_XDECREF(next_frame.cast());
    if is_back && report(r, NYHR_ATTRIBUTE, py_str("f_back")) {
        return 1;
    }
    gattr!(r, (*v).f_back, "f_back", NYHR_ATTRIBUTE);
    gattr!(r, PyStackRef_AsPyObjectBorrow((*iv).f_funcobj), "f_funcobj", NYHR_INTERATTR);
    if !co.is_null() {
        gattr!(r, co, "f_code", NYHR_ATTRIBUTE);
    } else {
        gattr!(r, executable, "f_executable", NYHR_INTERATTR);
    }
    gattr!(r, (*iv).f_builtins, "f_builtins", NYHR_ATTRIBUTE);
    gattr!(r, (*iv).f_globals, "f_globals", NYHR_ATTRIBUTE);
    gattr!(r, (*iv).f_locals, "f_locals", NYHR_INTERATTR);
    gattr!(r, (*v).f_trace, "f_trace", NYHR_ATTRIBUTE);
    gattr!(r, (*v).f_extra_locals, "f_extra_locals", NYHR_INTERATTR);
    gattr!(r, (*v).f_locals_cache, "f_locals_cache", NYHR_INTERATTR);
    gattr!(r, (*v).f_overwritten_fast_locals, "f_overwritten_fast_locals", NYHR_INTERATTR);
    if co.is_null() {
        return 0; // optimized frames: nothing more to report
    }
    let n = (*co).co_nlocalsplus as isize;
    let lp = localsplus(iv);
    for i in 0..n {
        let kind = _PyLocals_GetKind((*co).co_localspluskinds, i as c_int) as u32;
        let name = py::PyTuple_GET_ITEM((*co).co_localsplusnames, i);
        let val = PyStackRef_AsPyObjectBorrow(*lp.offset(i));
        if val.is_null() {
            continue;
        }
        if val == (*r).tgt && report(r, NYHR_LOCAL_VAR, py::Py_NewRef(name)) {
            return 1;
        }
        if kind & (CO_FAST_CELL | CO_FAST_FREE) == 0 {
            continue;
        }
        if py::Py_TYPE(val) == &raw mut PyCell_Type && (*val.cast::<PyCellObject>()).ob_ref == (*r).tgt && report(r, NYHR_CELL, py::Py_NewRef(name)) {
            return 1;
        }
    }
    // value stack
    let s = lp.offset(n);
    let e = (*iv).stackpointer;
    let mut p = s;
    while !e.is_null() && p < e {
        if PyStackRef_AsPyObjectBorrow(*p) == (*r).tgt && report(r, NYHR_STACK, py::PyLong_FromSsize_t(p.offset_from(s))) {
            return 1;
        }
        p = p.add(1);
    }
    0
}
check_sig!(frame_relate: Relate);

/// Frames: hidden if a local `_hiding_tag_` holds the view's tag; else the
/// frame's references, including those CPython's frame_traverse skips.
#[cfg_attr(ported = "frame_traverse", no_mangle)]
pub unsafe extern "C" fn frame_traverse(ta: *mut NyHeapTraverse) -> c_int {
    let (visit, arg) = ((*ta).visit, (*ta).arg);
    let v = (*ta).obj.cast::<PyFrameObject>();
    let iv = (*v).f_frame;
    let co = frame_code(iv);
    let lp = localsplus(iv);
    if !co.is_null() {
        for i in 0..(*co).co_nlocalsplus as isize {
            let kind = _PyLocals_GetKind((*co).co_localspluskinds, i as c_int) as u32;
            let name = py::PyTuple_GET_ITEM((*co).co_localsplusnames, i);
            if kind & CO_FAST_LOCAL != 0 && PyUnicode_EqualToUTF8(name, c"_hiding_tag_".as_ptr()) != 0 {
                if PyStackRef_AsPyObjectBorrow(*lp.offset(i)) == (*ta)._hiding_tag_ {
                    return 0;
                }
                break;
            }
        }
    }
    // _PyFrame_Traverse is not exposed, and CPython's frame_traverse only
    // calls it for frames owned by the frame object.
    let next_frame = py::PyFrame_GetBack(v.cast());
    if !next_frame.is_null() {
        let r = (visit.expect("NULL visitproc"))(next_frame.cast(), arg);
        py::Py_DECREF(next_frame.cast());
        if r != 0 {
            return r;
        }
    }
    visit!(visit, arg, (*v).f_trace);
    visit!(visit, arg, PyStackRef_AsPyObjectBorrow((*iv).f_funcobj));
    visit!(visit, arg, PyStackRef_AsPyObjectBorrow((*iv).f_executable));
    visit!(visit, arg, (*iv).f_builtins);
    visit!(visit, arg, (*iv).f_globals);
    visit!(visit, arg, (*iv).f_locals);
    visit!(visit, arg, (*v).f_extra_locals);
    visit!(visit, arg, (*v).f_locals_cache);
    visit!(visit, arg, (*v).f_overwritten_fast_locals);
    if co.is_null() {
        let e = (*iv).stackpointer;
        let mut p = lp;
        while !e.is_null() && p < e {
            visit!(visit, arg, PyStackRef_AsPyObjectBorrow(*p));
            p = p.add(1);
        }
    } else {
        for i in 0..(*co).co_nlocalsplus as isize {
            visit!(visit, arg, PyStackRef_AsPyObjectBorrow(*lp.offset(i)));
        }
    }
    0
}
check_sig!(frame_traverse: Traverse);

#[cfg_attr(ported = "traceback_relate", no_mangle)]
pub unsafe extern "C" fn traceback_relate(r: *mut NyHeapRelate) -> c_int {
    let v = &*(*r).src.cast::<PyTracebackObject>();
    gattr!(r, v.tb_next, "tb_next", NYHR_ATTRIBUTE);
    gattr!(r, v.tb_frame, "tb_frame", NYHR_ATTRIBUTE);
    0
}
check_sig!(traceback_relate: Relate);

#[cfg_attr(ported = "cell_relate", no_mangle)]
pub unsafe extern "C" fn cell_relate(r: *mut NyHeapRelate) -> c_int {
    gattr!(r, (*(*r).src.cast::<PyCellObject>()).ob_ref, "cell_contents", NYHR_ATTRIBUTE);
    0
}
check_sig!(cell_relate: Relate);

#[cfg_attr(ported = "meth_relate", no_mangle)]
pub unsafe extern "C" fn meth_relate(r: *mut NyHeapRelate) -> c_int {
    let v = &*(*r).src.cast::<PyCFunctionObject>();
    gattr!(r, v.m_self, "__self__", NYHR_ATTRIBUTE);
    gattr!(r, v.m_module, "__module__", NYHR_ATTRIBUTE);
    0
}
check_sig!(meth_relate: Relate);

// ---- code objects -----------------------------------------------------------

#[cfg_attr(ported = "code_traverse", no_mangle)]
pub unsafe extern "C" fn code_traverse(ta: *mut NyHeapTraverse) -> c_int {
    let (visit, arg) = ((*ta).visit, (*ta).arg);
    let co = &*(*ta).obj.cast::<PyCodeObject>();
    if !co._co_cached.is_null() {
        let c = &*co._co_cached;
        for o in [c._co_code, c._co_cellvars, c._co_freevars, c._co_varnames] {
            visit!(visit, arg, o);
        }
    }
    for o in [
        co.co_consts,
        co.co_names,
        co.co_exceptiontable,
        co.co_localsplusnames,
        co.co_localspluskinds,
        co.co_filename,
        co.co_name,
        co.co_qualname,
        co.co_linetable,
        co.co_weakreflist,
    ] {
        visit!(visit, arg, o);
    }
    0
}
check_sig!(code_traverse: Traverse);

#[cfg_attr(ported = "code_relate", no_mangle)]
pub unsafe extern "C" fn code_relate(r: *mut NyHeapRelate) -> c_int {
    let v = &*(*r).src.cast::<PyCodeObject>();
    if !v._co_cached.is_null() {
        let c = &*v._co_cached;
        gattr!(r, c._co_code, "co_code", NYHR_ATTRIBUTE);
        gattr!(r, c._co_cellvars, "co_cellvars", NYHR_ATTRIBUTE);
        gattr!(r, c._co_freevars, "co_freevars", NYHR_ATTRIBUTE);
        gattr!(r, c._co_varnames, "co_varnames", NYHR_ATTRIBUTE);
    }
    gattr!(r, v.co_consts, "co_consts", NYHR_ATTRIBUTE);
    gattr!(r, v.co_names, "co_names", NYHR_ATTRIBUTE);
    gattr!(r, v.co_exceptiontable, "co_exceptiontable", NYHR_ATTRIBUTE);
    gattr!(r, v.co_localsplusnames, "co_localsplusnames", NYHR_INTERATTR);
    gattr!(r, v.co_localspluskinds, "co_localspluskinds", NYHR_INTERATTR);
    gattr!(r, v.co_filename, "co_filename", NYHR_ATTRIBUTE);
    gattr!(r, v.co_name, "co_name", NYHR_ATTRIBUTE);
    gattr!(r, v.co_qualname, "co_qualname", NYHR_ATTRIBUTE);
    gattr!(r, v.co_linetable, "co_linetable", NYHR_ATTRIBUTE);
    gattr!(r, v.co_weakreflist, "co_weakreflist", NYHR_ATTRIBUTE);
    0
}
check_sig!(code_relate: Relate);

// ---- types ----------------------------------------------------------------------

/// Static builtin types keep their dict and subclasses in per-interpreter
/// state, found by the index stored in tp_subclasses.
unsafe fn static_type_state(type_: *mut PyTypeObject) -> *mut managed_static_type_state {
    let is = py::PyInterpreterState_Get().cast::<_is>();
    let index = ((*type_).tp_subclasses as usize).wrapping_sub(1);
    let adj = crate::internals::gil_adj() + heapy_py314_interp_qsbr_adj;
    if index <= _Py_MAX_MANAGED_STATIC_BUILTIN_TYPES as usize {
        let state = crate::internals::adjusted((*is).types.builtins.initialized.as_mut_ptr().add(index), adj);
        if (*state).type_ == type_.cast() {
            return state;
        }
    }
    if index <= _Py_MAX_MANAGED_STATIC_EXT_TYPES as usize {
        let state = crate::internals::adjusted((*is).types.for_extensions.initialized.as_mut_ptr().add(index), adj);
        if (*state).type_ == type_.cast() {
            return state;
        }
    }
    let name = std::ffi::CStr::from_ptr((*type_).tp_name).to_string_lossy();
    let msg = std::ffi::CString::new(format!("Unable to find managed_static_type_state for {name}")).unwrap();
    py::PyErr_SetString(py::PyExc_RuntimeError, msg.as_ptr());
    null_mut()
}

/// (tp_dict, tp_subclasses) of a type, from the interpreter state for
/// static builtin types; None with an exception set on failure.
unsafe fn type_dict_subclasses(type_: *mut PyTypeObject) -> Option<(*mut PyObject, *mut PyObject)> {
    if (*type_).tp_flags & _Py_TPFLAGS_STATIC_BUILTIN as std::ffi::c_ulong != 0 {
        let state = static_type_state(type_);
        if state.is_null() {
            return None;
        }
        Some(((*state).tp_dict, (*state).tp_subclasses))
    } else {
        Some(((*type_).tp_dict, (*type_).tp_subclasses.cast()))
    }
}

/// Types, adapted from CPython's type_traverse: also static types, and also
/// tp_subclasses and the slots of heap types.
#[cfg_attr(ported = "type_traverse", no_mangle)]
pub unsafe extern "C" fn type_traverse(ta: *mut NyHeapTraverse) -> c_int {
    let (visit, arg) = ((*ta).visit, (*ta).arg);
    let type_ = (*ta).obj.cast::<PyTypeObject>();
    let Some((dict, subclasses)) = type_dict_subclasses(type_) else { return -1 };
    let t = &*type_;
    for o in [dict, subclasses, t.tp_mro, t.tp_bases, t.tp_cache, t.tp_base.cast()] {
        visit!(visit, arg, o);
    }
    if t.tp_flags & py::Py_TPFLAGS_HEAPTYPE == 0 {
        return 0;
    }
    let et = &*type_.cast::<PyHeapTypeObject>();
    for o in [et.ht_name, et.ht_slots, et.ht_qualname, et.ht_module] {
        visit!(visit, arg, o);
    }
    0
}
check_sig!(type_traverse: Traverse);

#[cfg_attr(ported = "type_relate", no_mangle)]
pub unsafe extern "C" fn type_relate(r: *mut NyHeapRelate) -> c_int {
    let type_ = (*r).src.cast::<PyTypeObject>();
    let Some((dict, subclasses)) = type_dict_subclasses(type_) else { return -1 };
    let t = &*type_;
    gattr!(r, dict, "__dict__", NYHR_ATTRIBUTE);
    gattr!(r, subclasses, "tp_subclasses", NYHR_INTERATTR);
    gattr!(r, t.tp_mro, "__mro__", NYHR_ATTRIBUTE);
    gattr!(r, t.tp_bases, "__bases__", NYHR_ATTRIBUTE);
    gattr!(r, t.tp_cache, "tp_cache", NYHR_INTERATTR);
    gattr!(r, t.tp_base, "__base__", NYHR_ATTRIBUTE);
    if t.tp_flags & py::Py_TPFLAGS_HEAPTYPE == 0 {
        return 0;
    }
    let et = &*type_.cast::<PyHeapTypeObject>();
    gattr!(r, et.ht_name, "__name__", NYHR_ATTRIBUTE);
    gattr!(r, et.ht_slots, "__slots__", NYHR_ATTRIBUTE);
    gattr!(r, et.ht_qualname, "__qualname__", NYHR_ATTRIBUTE);
    gattr!(r, et.ht_module, "ht_module", NYHR_INTERATTR);
    0
}
check_sig!(type_relate: Relate);

/// Fill in the types of the NyStdTypes_HeapDef table (C data), in its order.
#[cfg_attr(ported = "NyStdTypes_init_once", no_mangle)]
pub unsafe extern "C" fn NyStdTypes_init_once() {
    let types: [*mut PyTypeObject; 14] = [
        &raw mut py::PyDict_Type,
        &raw mut py::PyList_Type,
        &raw mut py::PyTuple_Type,
        &raw mut py::PySet_Type,
        &raw mut py::PyFrozenSet_Type,
        &raw mut py::PyFunction_Type,
        &raw mut py::PyModule_Type,
        &raw mut py::PyFrame_Type,
        &raw mut py::PyTraceBack_Type,
        &raw mut PyCell_Type,
        &raw mut py::PyCFunction_Type,
        &raw mut py::PyCode_Type,
        &raw mut py::PyType_Type,
        &raw mut py::PyDictProxy_Type,
    ];
    let table: *mut NyHeapDef = (&raw mut NyStdTypes_HeapDef).cast();
    for (i, t) in types.into_iter().enumerate() {
        (*table.add(i)).type_ = t;
    }
}
check_sig!(NyStdTypes_init_once: unsafe extern "C" fn());
