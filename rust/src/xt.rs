//! The HeapView traversal core (from src/heapy/hv.c): the per-view table of
//! "extra type" records that says how to size, traverse and relate objects
//! of each type, and the HeapView type slots.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::mem::size_of;
use std::ptr::{null_mut, NonNull};

use pyo3_ffi as py;
use pyo3_ffi::{PyObject, PyTypeObject};

use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::stw::{StackNodeSet, StopWorld, WorkList};
use crate::util::py_str;

type Visit = Option<unsafe extern "C" fn(*mut PyObject, *mut c_void) -> c_int>;
type XtTraverse = unsafe extern "C" fn(*mut ExtraType, *mut PyObject, Visit, *mut c_void) -> c_int;
type XtRelate = unsafe extern "C" fn(*mut ExtraType, *mut NyHeapRelate) -> c_int;

const XT_SIZE: usize = 1024;
const XT_MASK: usize = XT_SIZE - 1;
const ALIGN_MASK: usize = size_of::<*mut c_void>() - 1;
const PY_T_OBJECT: c_int = 6; // _Py_T_OBJECT
const PY_T_OBJECT_EX: c_int = 16; // Py_T_OBJECT_EX
const PY_TPFLAGS_INLINE_VALUES: std::ffi::c_ulong = 1 << 2;

fn xt_hash(type_: *mut PyTypeObject) -> usize {
    ((type_ as usize) >> 4) & XT_MASK
}

unsafe fn set_error(exc: *mut PyObject, msg: String) {
    let msg = CString::new(msg).unwrap_or_else(|_| CString::new("heapy error").unwrap());
    py::PyErr_SetString(exc, msg.as_ptr());
}

unsafe fn type_name(t: *mut PyTypeObject) -> String {
    let n = (*t).tp_name;
    if n.is_null() {
        "<unknown>".into()
    } else {
        CStr::from_ptr(n).to_string_lossy().into_owned()
    }
}

/// Debug check that a memo key is one whose hash and equality run no
/// Python code (only builtin immutable types).
#[cfg_attr(ported = "NY_ASSERT_IMMUTABLE_BUILTIN", no_mangle)]
pub unsafe extern "C" fn NY_ASSERT_IMMUTABLE_BUILTIN(ms: *mut HeapycState, obj: *mut PyObject) {
    if obj == py::Py_None() || obj == py::Py_True() || obj == py::Py_False() {
        return;
    }
    let t = py::Py_TYPE(obj);
    if t == &raw mut py::PyBool_Type
        || t == &raw mut py::PyLong_Type
        || t == &raw mut py::PyUnicode_Type
        || t == (*ms).NodeTuple_Type // its hash does not depend on its items' hashes
        || t == (*(*ms).nodeset_exports).immnodeset_type
    {
        return;
    }
    if t == &raw mut py::PyTuple_Type {
        for i in 0..py::PyTuple_GET_SIZE(obj) {
            NY_ASSERT_IMMUTABLE_BUILTIN(ms, py::PyTuple_GetItem(obj, i));
        }
        return;
    }
    py::Py_FatalError((*t).tp_name);
}
check_sig!(NY_ASSERT_IMMUTABLE_BUILTIN: unsafe extern "C" fn(*mut HeapycState, *mut PyObject));

// ---- HeapView type slots ------------------------------------------------------

unsafe fn xt_records<'a>(hv: *mut NyHeapViewObject) -> impl Iterator<Item = *mut ExtraType> + 'a {
    let table = (*hv).xt_table;
    let size = if table.is_null() { 0 } else { (*hv).xt_size };
    (0..size).flat_map(move |i| {
        let mut xt = *table.add(i);
        std::iter::from_fn(move || {
            let cur = NonNull::new(xt)?.as_ptr();
            xt = (*cur).xt_next;
            Some(cur)
        })
    })
}

#[cfg_attr(ported = "hv_gc_traverse", no_mangle)]
pub unsafe extern "C" fn hv_gc_traverse(hv: *mut NyHeapViewObject, visit: Visit, arg: *mut c_void) -> c_int {
    visit!(visit, arg, py::Py_TYPE(hv.cast()));
    let h = &*hv;
    for o in [h.root, h.limitframe, h._hiding_tag_, h.static_types, h.weak_type_callback] {
        visit!(visit, arg, o);
    }
    for xt in xt_records(hv) {
        visit!(visit, arg, (*xt).xt_weak_type);
    }
    0
}
check_sig!(hv_gc_traverse: unsafe extern "C" fn(*mut NyHeapViewObject, Visit, *mut c_void) -> c_int);

unsafe fn xt_free_table(table: *mut *mut ExtraType, size: usize) {
    if table.is_null() {
        return;
    }
    for i in 0..size {
        let mut xt = *table.add(i);
        while !xt.is_null() {
            let next = (*xt).xt_next;
            py::Py_XDECREF(std::mem::replace(&mut (*xt).xt_weak_type, null_mut()));
            py::PyMem_Free(xt.cast());
            xt = next;
        }
    }
    py::PyMem_Free(table.cast());
}

#[cfg_attr(ported = "hv_gc_clear", no_mangle)]
pub unsafe extern "C" fn hv_gc_clear(hv: *mut NyHeapViewObject) -> c_int {
    let h = &mut *hv;
    let table = std::mem::replace(&mut h.xt_table, null_mut());
    for field in [&mut h.root, &mut h.limitframe, &mut h._hiding_tag_, &mut h.static_types, &mut h.weak_type_callback] {
        py::Py_XDECREF(std::mem::replace(field, null_mut()));
    }
    xt_free_table(table, h.xt_size);
    0
}
check_sig!(hv_gc_clear: unsafe extern "C" fn(*mut NyHeapViewObject) -> c_int);

#[cfg_attr(ported = "hv_dealloc", no_mangle)]
pub unsafe extern "C" fn hv_dealloc(v: *mut PyObject) {
    if py::PyObject_CallFinalizerFromDealloc(v) != 0 {
        return; // resurrected
    }
    let tp = py::Py_TYPE(v);
    py::PyObject_GC_UnTrack(v.cast());
    hv_gc_clear(v.cast());
    ((*tp).tp_free.expect("HeapView type without tp_free"))(v.cast());
    py::Py_DECREF(tp.cast());
}
check_sig!(hv_dealloc: unsafe extern "C" fn(*mut PyObject));

// ---- sizes ----------------------------------------------------------------------

/// Size of an object without a heap definition: sys.getsizeof, or the
/// basic+item size for objects that do not support it.
#[cfg_attr(ported = "hv_default_size", no_mangle)]
pub unsafe extern "C" fn hv_default_size(obj: *mut PyObject) -> usize {
    if !py::PyErr_Occurred().is_null() {
        return usize::MAX;
    }
    let z = _PySys_GetSizeOf(obj);
    if py::PyErr_Occurred().is_null() || py::PyErr_ExceptionMatches(py::PyExc_TypeError) == 0 {
        return z;
    }
    py::PyErr_Clear();
    let t = py::Py_TYPE(obj);
    let mut z = (*t).tp_basicsize as usize;
    if (*t).tp_itemsize != 0 {
        let itemsize = (*t).tp_itemsize.unsigned_abs(); // negative for int
        z += py::Py_SIZE(obj) as usize * itemsize;
        z = (z + ALIGN_MASK) & !ALIGN_MASK;
    }
    if py::PyObject_IS_GC(obj) != 0 {
        z += size_of::<PyGC_Head>();
    }
    z
}
check_sig!(hv_default_size: unsafe extern "C" fn(*mut PyObject) -> usize);

#[cfg_attr(ported = "xt_error_size", no_mangle)]
pub unsafe extern "C" fn xt_error_size(_obj: *mut PyObject) -> usize {
    usize::MAX
}
check_sig!(xt_error_size: unsafe extern "C" fn(*mut PyObject) -> usize);

// ---- relate: how src refers to tgt --------------------------------------------

/// Relations through the object members (tp_members) of `type_`.
unsafe fn owht_relate(r: *mut NyHeapRelate, type_: *mut PyTypeObject) -> bool {
    let v = (*r).src;
    let mut mp = (*type_).tp_members;
    if mp.is_null() {
        return false;
    }
    while !(*mp).name.is_null() {
        let m = &*mp;
        if (m.type_code == PY_T_OBJECT_EX || m.type_code == PY_T_OBJECT)
            && *v.cast::<u8>().offset(m.offset).cast::<*mut PyObject>() == (*r).tgt
            && ((*r).visit.expect("NULL relate visit"))(NYHR_ATTRIBUTE, py::PyUnicode_FromString(m.name), r) != 0
        {
            return true;
        }
        mp = mp.add(1);
    }
    false
}

/// Members, then the instance __dict__ and its items.
#[cfg_attr(ported = "xt_default_relate", no_mangle)]
pub unsafe extern "C" fn xt_default_relate(xt: *mut ExtraType, r: *mut NyHeapRelate) -> c_int {
    if owht_relate(r, (*xt).xt_type) {
        return 1;
    }
    let dictptr = _PyObject_GetDictPtr((*r).src);
    if !dictptr.is_null() {
        if *dictptr == (*r).tgt
            && ((*r).visit.expect("NULL relate visit"))(NYHR_ATTRIBUTE, py::PyUnicode_FromString(c"__dict__".as_ptr()), r) != 0
        {
            return 1;
        }
        if dict_relate_kv(r, *dictptr, NYHR_HASATTR as c_int, NYHR_ATTRIBUTE as c_int) != 0 {
            return 1;
        }
    }
    0
}
check_sig!(xt_default_relate: XtRelate);

#[cfg_attr(ported = "xt_hd_relate", no_mangle)]
pub unsafe extern "C" fn xt_hd_relate(xt: *mut ExtraType, r: *mut NyHeapRelate) -> c_int {
    ((*(*xt).xt_hd).relate.expect("heapdef without relate"))(r)
}
check_sig!(xt_hd_relate: XtRelate);

/// For subtypes: their own members, then the base type's relate.
#[cfg_attr(ported = "xt_inherited_relate", no_mangle)]
pub unsafe extern "C" fn xt_inherited_relate(xt: *mut ExtraType, r: *mut NyHeapRelate) -> c_int {
    if owht_relate(r, (*xt).xt_type) {
        return 1;
    }
    let base = (*xt).xt_base;
    ((*base).xt_relate.expect("ExtraType without xt_relate"))(base, r)
}
check_sig!(xt_inherited_relate: XtRelate);

#[cfg_attr(ported = "xt_error_relate", no_mangle)]
pub unsafe extern "C" fn xt_error_relate(_xt: *mut ExtraType, _r: *mut NyHeapRelate) -> c_int {
    -1
}
check_sig!(xt_error_relate: XtRelate);

// ---- traverse -------------------------------------------------------------------

#[cfg_attr(ported = "xt_error_traverse", no_mangle)]
pub unsafe extern "C" fn xt_error_traverse(_xt: *mut ExtraType, _obj: *mut PyObject, _visit: Visit, _arg: *mut c_void) -> c_int {
    -1
}
check_sig!(xt_error_traverse: XtTraverse);

#[cfg_attr(ported = "xt_tp_traverse", no_mangle)]
pub unsafe extern "C" fn xt_tp_traverse(_xt: *mut ExtraType, obj: *mut PyObject, visit: Visit, arg: *mut c_void) -> c_int {
    let trav = (*py::Py_TYPE(obj)).tp_traverse.expect("type without tp_traverse");
    trav(obj, crate::util::visitproc_of(visit), arg)
}
check_sig!(xt_tp_traverse: XtTraverse);

/// Let pending signals (Ctrl-C) interrupt a long traversal.
unsafe fn maybe_check_signals() -> c_int {
    py::PyErr_CheckSignals();
    if py::PyErr_Occurred().is_null() {
        0
    } else {
        -1
    }
}

/// Traverse through the type's heap definition (NyHeapDef.traverse).
#[cfg_attr(ported = "xt_hd_traverse", no_mangle)]
pub unsafe extern "C" fn xt_hd_traverse(xt: *mut ExtraType, obj: *mut PyObject, visit: Visit, arg: *mut c_void) -> c_int {
    let hv = (*xt).xt_hv;
    let mut ta = NyHeapTraverse { flags: 0, hv: hv.cast(), obj, arg, visit, _hiding_tag_: (*hv)._hiding_tag_ };
    // A signal handler may run Python code that frees obj, which the
    // traversal holds only borrowed: keep it alive meanwhile.
    py::Py_INCREF(obj);
    let r = if maybe_check_signals() == -1 {
        -1
    } else {
        ((*(*xt).xt_hd).traverse.expect("heapdef without traverse"))(&mut ta)
    };
    py::Py_DECREF(obj);
    r
}
check_sig!(xt_hd_traverse: XtTraverse);

/// Traverse obj with its ExtraType, after making the instance dict visible.
#[cfg_attr(ported = "xt_traverse", no_mangle)]
pub unsafe extern "C" fn xt_traverse(xt: *mut ExtraType, obj: *mut PyObject, visit: Visit, arg: *mut c_void) -> c_int {
    let t = py::Py_TYPE(obj);
    if (*t).tp_flags & py::Py_TPFLAGS_MANAGED_DICT != 0 {
        // There is no way to tell managed-dict entries from other
        // references, so materialize the dict to keep results stable.
        _PyObject_GetDictPtr(obj);
        if (*t).tp_flags & PY_TPFLAGS_INLINE_VALUES != 0 {
            // PyObject_VisitManagedDict would visit the inline values, not
            // the dict: visit the dict here, and skip a hidden object
            // entirely, since tp_traverse would ignore its _hiding_tag_.
            let dict: *mut PyObject = _PyObject_GetManagedDict(obj).cast();
            visit!(visit, arg, dict);
            if !dict.is_null() {
                match hv_is_dict_hidden((*xt).xt_hv, dict) {
                    -1 => return -1,
                    0 => {}
                    _ => return 0,
                }
            }
        }
    }
    match (*xt).xt_trav_code as u32 {
        XT_NO => 0,
        XT_TP => ((*t).tp_traverse.expect("type without tp_traverse"))(obj, crate::util::visitproc_of(visit), arg),
        _ => ((*xt).xt_traverse.expect("ExtraType without xt_traverse"))(xt, obj, visit, arg),
    }
}
check_sig!(xt_traverse: XtTraverse);

// ---- the ExtraType table ----------------------------------------------------------

/// Heap definition for types without one: default size only.
static mut DEFAULT_HD: NyHeapDef = NyHeapDef {
    flags: 0,
    type_: null_mut(),
    size: Some(hv_default_size),
    traverse: None,
    relate: None,
    resv3: null_mut(),
    resv4: null_mut(),
    resv5: null_mut(),
};

unsafe fn xt_findout_traverse(xt: *mut ExtraType) {
    let (f, code): (XtTraverse, u32) = if (*(*xt).xt_hd).traverse.is_some() {
        (xt_hd_traverse, XT_HD)
    } else if (*(*xt).xt_type).tp_traverse.is_some() {
        (xt_tp_traverse, XT_TP)
    } else {
        (crate::hv::xt_no_traverse, XT_NO)
    };
    (*xt).xt_traverse = Some(f);
    (*xt).xt_trav_code = code as c_int;
}

unsafe fn xt_set_heapdef(xt: *mut ExtraType, hd: *mut NyHeapDef) {
    (*xt).xt_hd = hd;
    xt_findout_traverse(xt);
    (*xt).xt_size = Some((*hd).size.unwrap_or(hv_default_size));
    (*xt).xt_relate = Some(if (*hd).relate.is_some() { xt_hd_relate } else { xt_default_relate });
}

/// A new zeroed ExtraType for `type_` stored at *xtp, with a weak reference
/// to the type that removes the record when the type is collected.
unsafe fn new_xt_at(hv: *mut NyHeapViewObject, type_: *mut PyTypeObject, xtp: *mut *mut ExtraType) -> *mut ExtraType {
    if py::Py_TYPE(type_.cast()).is_null() {
        hv_set_null_metatype_error(type_);
        return null_mut();
    }
    let xt = py::PyMem_Calloc(1, size_of::<ExtraType>()).cast::<ExtraType>();
    if xt.is_null() {
        py::PyErr_NoMemory();
        return null_mut();
    }
    (*xt).xt_hv = hv;
    (*xt).xt_type = type_;
    (*xt).xt_weak_type = py::PyWeakref_NewRef(type_.cast(), (*hv).weak_type_callback);
    if (*xt).xt_weak_type.is_null() {
        py::PyMem_Free(xt.cast());
        return null_mut();
    }
    *xtp = xt;
    xt
}

/// A new ExtraType for a type that must not have one yet.
unsafe fn new_xt_for_type(hv: *mut NyHeapViewObject, type_: *mut PyTypeObject) -> *mut ExtraType {
    let mut xtp = (*hv).xt_table.add(xt_hash(type_));
    while !(*xtp).is_null() {
        if (**xtp).xt_type == type_ {
            set_error(py::PyExc_ValueError, format!("Duplicate heap definition for type '{:.50}'", type_name(type_)));
            return null_mut();
        }
        xtp = &raw mut (**xtp).xt_next;
    }
    new_xt_at(hv, type_, xtp)
}

/// A new ExtraType derived from the base type's (or the default one).
unsafe fn new_extra_type(hv: *mut NyHeapViewObject, type_: *mut PyTypeObject) -> *mut ExtraType {
    let base_type = (*type_).tp_base;
    if base_type.is_null() {
        let xt = new_xt_for_type(hv, type_);
        if !xt.is_null() {
            xt_set_heapdef(xt, &raw mut DEFAULT_HD);
        }
        return xt;
    }
    let base = hv_extra_type(hv, base_type);
    if base == &raw mut xt_error {
        return null_mut();
    }
    let xt = new_xt_for_type(hv, type_);
    if xt.is_null() {
        return null_mut();
    }
    (*xt).xt_base = base;
    (*xt).xt_hd = (*base).xt_hd;
    if (*base).xt_trav_code as u32 == XT_HE {
        (*xt).xt_he_xt = (*base).xt_he_xt;
        (*xt).xt_trav_code = (*base).xt_trav_code;
        (*xt).xt_traverse = (*base).xt_traverse;
        (*xt).xt_he_traverse = (*base).xt_he_traverse;
        (*xt).xt_he_offs = (*base).xt_he_offs;
    } else {
        xt_findout_traverse(xt);
    }
    (*xt).xt_size = (*base).xt_size;
    (*xt).xt_relate = Some(xt_inherited_relate);
    xt
}

/// The ExtraType of `type_`, created on first use; &xt_error on failure.
#[cfg_attr(ported = "hv_extra_type", no_mangle)]
pub unsafe extern "C" fn hv_extra_type(hv: *mut NyHeapViewObject, type_: *mut PyTypeObject) -> *mut ExtraType {
    let mut xt = *(*hv).xt_table.add(xt_hash(type_));
    while !xt.is_null() {
        if (*xt).xt_type == type_ {
            return xt;
        }
        xt = (*xt).xt_next;
    }
    let xt = new_extra_type(hv, type_);
    if xt.is_null() {
        &raw mut xt_error
    } else {
        xt
    }
}
check_sig!(hv_extra_type: unsafe extern "C" fn(*mut NyHeapViewObject, *mut PyTypeObject) -> *mut ExtraType);

/// SystemError for an object whose type was never PyType_Ready'd (NULL
/// metatype). Only tp_name is read: anything else would crash.
#[cfg_attr(ported = "hv_set_null_metatype_error", no_mangle)]
pub unsafe extern "C" fn hv_set_null_metatype_error(type_: *mut PyTypeObject) {
    set_error(
        py::PyExc_SystemError,
        format!(
            "heapy: cannot inspect an object whose type '{:.200}' (at {:p}) has a NULL metatype (ob_type); \
             the type was never PyType_Ready()'d, which is invalid. This usually means a C extension \
             statically declared a type with PyVarObject_HEAD_INIT(NULL, ...) and never readied it.",
            type_name(type_),
            type_
        ),
    );
}
check_sig!(hv_set_null_metatype_error: unsafe extern "C" fn(*mut PyTypeObject));

// ---- per-object entry points ------------------------------------------------------

#[cfg_attr(ported = "hv_mutnodeset_new", no_mangle)]
pub unsafe extern "C" fn hv_mutnodeset_new(hv: *mut NyHeapViewObject) -> *mut NyNodeSetObject {
    NyMutNodeSet_NewHiding((*(*(*hv).ms).nodeset_exports).ms, (*hv)._hiding_tag_)
}
check_sig!(hv_mutnodeset_new: unsafe extern "C" fn(*mut NyHeapViewObject) -> *mut NyNodeSetObject);

#[cfg_attr(ported = "hv_std_size", no_mangle)]
pub unsafe extern "C" fn hv_std_size(hv: *mut NyHeapViewObject, obj: *mut PyObject) -> usize {
    let xt = hv_extra_type(hv, py::Py_TYPE(obj));
    ((*xt).xt_size.expect("ExtraType without xt_size"))(obj)
}
check_sig!(hv_std_size: unsafe extern "C" fn(*mut NyHeapViewObject, *mut PyObject) -> usize);

/// Report the relations from hr.src to hr.tgt to hr.visit.
#[cfg_attr(ported = "hv_std_relate", no_mangle)]
pub unsafe extern "C" fn hv_std_relate(hr: *mut NyHeapRelate) -> c_int {
    let xt = hv_extra_type((*hr).hv.cast(), py::Py_TYPE((*hr).src));
    if py::Py_TYPE((*hr).src).cast() == (*hr).tgt
        && ((*hr).visit.expect("NULL relate visit"))(NYHR_INTERATTR, py_str("ob_type"), hr) != 0
    {
        return 0;
    }
    ((*xt).xt_relate.expect("ExtraType without xt_relate"))(xt, hr)
}
check_sig!(hv_std_relate: unsafe extern "C" fn(*mut NyHeapRelate) -> c_int);

#[cfg_attr(ported = "hv_std_traverse", no_mangle)]
pub unsafe extern "C" fn hv_std_traverse(hv: *mut NyHeapViewObject, obj: *mut PyObject, visit: Visit, arg: *mut c_void) -> c_int {
    xt_traverse(hv_extra_type(hv, py::Py_TYPE(obj)), obj, visit, arg)
}
check_sig!(hv_std_traverse: unsafe extern "C" fn(*mut NyHeapViewObject, *mut PyObject, Visit, *mut c_void) -> c_int);

/// Whether dict has `_hiding_tag_` set to the view's tag. Iterates instead
/// of looking up, since a lookup may run Python code while the world is
/// stopped.
#[cfg_attr(ported = "hv_is_dict_hidden", no_mangle)]
pub unsafe extern "C" fn hv_is_dict_hidden(hv: *mut NyHeapViewObject, obj: *mut PyObject) -> c_int {
    let (mut pos, mut key, mut value) = (0isize, null_mut(), null_mut());
    while py::PyDict_Next(obj, &mut pos, &mut key, &mut value) != 0 {
        if py::PyUnicode_CheckExact(key) != 0 && PyUnicode_EqualToUTF8(key, c"_hiding_tag_".as_ptr()) != 0 {
            return (value == (*hv)._hiding_tag_) as c_int;
        }
    }
    0
}
check_sig!(hv_is_dict_hidden: unsafe extern "C" fn(*mut NyHeapViewObject, *mut PyObject) -> c_int);

/// Whether obj is hidden from the view: by a _hiding_tag_ slot or dict
/// entry, by registration as a hidden type, or being the RootState.
#[cfg_attr(ported = "hv_is_obj_hidden", no_mangle)]
pub unsafe extern "C" fn hv_is_obj_hidden(hv: *mut NyHeapViewObject, obj: *mut PyObject) -> c_int {
    let type_ = py::Py_TYPE(obj);
    let xt = hv_extra_type(hv, type_);
    if xt == &raw mut xt_error {
        return -1;
    }
    match (*xt).xt_trav_code as u32 {
        XT_HE => {
            let phe = obj.cast::<u8>().offset((*xt).xt_he_offs).cast::<*mut PyObject>();
            (*phe == (*hv)._hiding_tag_) as c_int
        }
        XT_HI => 1,
        _ if type_ == (*(*hv).ms).RootState_Type => 1, // see Notes Apr 20 2005
        _ => {
            let dp = _PyObject_GetDictPtr(obj);
            if !dp.is_null() && !(*dp).is_null() {
                hv_is_dict_hidden(hv, *dp)
            } else {
                0
            }
        }
    }
}
check_sig!(hv_is_obj_hidden: unsafe extern "C" fn(*mut NyHeapViewObject, *mut PyObject) -> c_int);

#[repr(C)]
struct CMSTravArg {
    hv: *mut NyHeapViewObject,
    rm: *mut WorkList,
}

unsafe extern "C" fn hv_cms_rec(obj: *mut PyObject, ta: *mut CMSTravArg) -> c_int {
    match hv_is_obj_hidden((*ta).hv, obj) {
        -1 => -1,
        0 => 0,
        _ => (*(*ta).rm).push(obj),
    }
}

/// Remove the hidden objects from a result set.
#[cfg_attr(ported = "hv_cleanup_mutset", no_mangle)]
pub unsafe extern "C" fn hv_cleanup_mutset(hv: *mut NyHeapViewObject, ns: *mut NyNodeSetObject) -> c_int {
    let mut hidden = WorkList::new();
    if hidden.init((*hv).ms) == -1 {
        return -1;
    }
    let mut ta = CMSTravArg { hv, rm: &mut hidden };
    if NyNodeSet_iterate(ns, as_visitproc!(hv_cms_rec, CMSTravArg), (&raw mut ta).cast()) == -1 {
        return -1;
    }
    while hidden.len() > 0 {
        let obj = hidden.pop();
        if NyNodeSet_clrobj(ns, obj) == -1 {
            return -1;
        }
    }
    0
}
check_sig!(hv_cleanup_mutset: unsafe extern "C" fn(*mut NyHeapViewObject, *mut NyNodeSetObject) -> c_int);

// ---- construction -------------------------------------------------------------------

unsafe fn add_heapdefs_array(hv: *mut NyHeapViewObject, mut hd: *mut NyHeapDef) -> bool {
    while !(*hd).type_.is_null() {
        let xt = new_xt_for_type(hv, (*hd).type_);
        if xt.is_null() {
            return false;
        }
        xt_set_heapdef(xt, hd);
        hd = hd.add(1);
    }
    true
}

/// Heap definitions from `<package>._NyHeapDefs_` capsules.
unsafe fn add_heapdefs_tuple(hv: *mut NyHeapViewObject, heapdefs: *mut PyObject) -> bool {
    for i in 0..py::PyTuple_Size(heapdefs) {
        let obj = py::PyTuple_GetItem(heapdefs, i);
        if py::PyCapsule_CheckExact(obj) == 0 {
            py::PyErr_SetString(py::PyExc_TypeError, c"heapdefs must be a capsule object".as_ptr());
            return false;
        }
        let name = py::PyCapsule_GetName(obj);
        if name.is_null() || !CStr::from_ptr(name).to_bytes().ends_with(b"._NyHeapDefs_") {
            py::PyErr_SetString(py::PyExc_TypeError, c"heapdefs must be named <package name>._NyHeapDefs_".as_ptr());
            return false;
        }
        let hd = py::PyCapsule_GetPointer(obj, name).cast::<NyHeapDef>();
        if hd.is_null() || !add_heapdefs_array(hv, hd) {
            return false;
        }
    }
    true
}

/// Create a HeapView of `type_` over `root` with the standard, heapyc and
/// given heap definitions.
#[cfg_attr(ported = "NyHeapView_SubTypeNew", no_mangle)]
pub unsafe extern "C" fn NyHeapView_SubTypeNew(type_: *mut PyTypeObject, root: *mut PyObject, heapdefs: *mut PyTupleObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms: *mut HeapycState = NyType_AssertModuleState(type_, &raw mut heapyc_def).cast();
        let hv = ((*type_).tp_alloc.expect("HeapView type without tp_alloc"))(type_, 1).cast::<NyHeapViewObject>();
        if hv.is_null() {
            return null_mut();
        }
        let h = &mut *hv;
        h.ms = ms;
        h.root = py::Py_NewRef(root);
        h.limitframe = null_mut();
        h._hiding_tag_ = py::Py_NewRef(py::Py_None());
        h.static_types = null_mut();
        h.xt_size = XT_SIZE;
        h.xt_mask = XT_MASK as c_int;
        h.weak_type_callback = null_mut();
        h.xt_table = null_mut();
        // hv can now be deallocated safely; allocate the rest.
        let ok = (|| {
            h.weak_type_callback = py::PyObject_GetAttrString(hv.cast(), c"delete_extra_type".as_ptr());
            if h.weak_type_callback.is_null() {
                return false;
            }
            h.xt_table = py::PyMem_Calloc(XT_SIZE, size_of::<*mut ExtraType>()).cast();
            if h.xt_table.is_null() {
                py::PyErr_NoMemory();
                return false;
            }
            h.static_types = NyMutNodeSet_New((*(*ms).nodeset_exports).ms).cast();
            !h.static_types.is_null()
                && add_heapdefs_array(hv, (&raw mut NyStdTypes_HeapDef).cast())
                && add_heapdefs_array(hv, (*ms).HvTypes_HeapDef.as_mut_ptr())
                && add_heapdefs_tuple(hv, heapdefs.cast())
        })();
        if ok {
            hv.cast()
        } else {
            py::Py_DECREF(hv.cast());
            null_mut()
        }
    })
}
check_sig!(NyHeapView_SubTypeNew: unsafe extern "C" fn(*mut PyTypeObject, *mut PyObject, *mut PyTupleObject) -> *mut PyObject);

// ---- iteration over the whole heap ------------------------------------------------

#[repr(C)]
struct IterTravArg {
    hv: *mut NyHeapViewObject,
    visit: unsafe extern "C" fn(*mut PyObject, *mut c_void) -> c_int,
    arg: *mut c_void,
    hs: *mut NyNodeSetObject,
    to_visit: *mut WorkList,
}

unsafe extern "C" fn iter_rec(obj: *mut PyObject, ta: *mut IterTravArg) -> c_int {
    let ta = &mut *ta;
    // Objects with a single reference can only be reached once.
    if PyUnstable_Object_IsUniquelyReferenced(obj) == 0 {
        match NyNodeSet_setobj(ta.hs, obj) {
            0 => {}
            r if r < 0 => return r,
            _ => return 0,
        }
    }
    match (ta.visit)(obj, ta.arg) {
        0 => (*ta.to_visit).push(obj),
        r => r,
    }
}

/// Call visit for every object reachable from the root (hidden ones too).
#[cfg_attr(ported = "NyHeapView_iterate", no_mangle)]
pub unsafe extern "C" fn NyHeapView_iterate(hv: *mut NyHeapViewObject, visit: Visit, arg: *mut c_void) -> c_int {
    ffi_guard(|| unsafe {
        let _world = StopWorld::new();
        let mut hs = StackNodeSet::new();
        let mut to_visit = WorkList::new();
        if hs.init((*hv).ms) == -1 || to_visit.init((*hv).ms) == -1 {
            return -1;
        }
        let mut ta = IterTravArg {
            hv,
            visit: visit.expect("NULL visit"),
            arg,
            hs: hs.as_ptr(),
            to_visit: &mut to_visit,
        };
        let ta_ptr: *mut c_void = (&raw mut ta).cast();
        let root = (*hv).root;
        if !root.is_null() && iter_rec(root, &mut ta) == -1 {
            return -1;
        }
        while to_visit.len() > 0 {
            let obj = to_visit.pop();
            if obj.is_null() || hv_std_traverse(hv, obj, as_visitproc!(iter_rec, IterTravArg), ta_ptr) == -1 {
                return -1;
            }
        }
        0
    })
}
check_sig!(NyHeapView_iterate: unsafe extern "C" fn(*mut NyHeapViewObject, Visit, *mut c_void) -> c_int);

unsafe extern "C" fn hv_update_static_types_visitor(obj: *mut PyObject, hv: *mut NyHeapViewObject) -> c_int {
    if py::PyType_Check(obj) != 0 && (*obj.cast::<PyTypeObject>()).tp_flags & py::Py_TPFLAGS_HEAPTYPE == 0 {
        return NyNodeSet_setobj((*hv).static_types.cast(), obj);
    }
    0
}

/// Add the static (non-heap) types among `it` to hv.static_types.
#[cfg_attr(ported = "hv_update_static_types", no_mangle)]
pub unsafe extern "C" fn hv_update_static_types(hv: *mut NyHeapViewObject, it: *mut PyObject) -> c_int {
    iterable_iterate((*hv).ms, it, as_visitproc!(hv_update_static_types_visitor, NyHeapViewObject), hv.cast())
}
check_sig!(hv_update_static_types: unsafe extern "C" fn(*mut NyHeapViewObject, *mut PyObject) -> c_int);

/// Offset of the object member `member_name` in `type_` or its bases, or -1.
#[cfg_attr(ported = "hv_get_member_offset", no_mangle)]
pub unsafe extern "C" fn hv_get_member_offset(type_: *mut PyTypeObject, member_name: *mut c_char) -> isize {
    // tp_mro may be swapped concurrently on free-threaded 3.14; this path
    // is cold, so the C version stops the world, and so do we.
    let _world = StopWorld::new();
    let want = CStr::from_ptr(member_name);
    let mro = (*type_).tp_mro;
    if !mro.is_null() {
        for i in 0..py::PyTuple_GET_SIZE(mro) {
            let t = py::PyTuple_GET_ITEM(mro, i);
            if py::PyType_Check(t) == 0 {
                continue;
            }
            let mut mp = (*t.cast::<PyTypeObject>()).tp_members;
            if mp.is_null() {
                continue;
            }
            while !(*mp).name.is_null() {
                if CStr::from_ptr((*mp).name) == want {
                    return (*mp).offset;
                }
                mp = mp.add(1);
            }
        }
    }
    -1
}
check_sig!(hv_get_member_offset: unsafe extern "C" fn(*mut PyTypeObject, *mut c_char) -> isize);
