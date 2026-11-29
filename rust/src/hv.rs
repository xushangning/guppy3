//! HeapView methods (from src/heapy/hv.c).

use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};

use pyo3_ffi as py;
use pyo3_ffi::{PyObject, PyTypeObject};

use crate::ffi::*;
use crate::guard::ffi_guard;

type Traverse = unsafe extern "C" fn(*mut ExtraType, *mut PyObject, visitproc, *mut c_void) -> c_int;
type MethodKw =
    unsafe extern "C" fn(*mut NyHeapViewObject, *mut PyObject, *mut PyObject) -> *mut PyObject;

/// `HeapView(root, heapdefs:tuple)`: tp_new of HeapView.
#[cfg_attr(ported = "hv_new", no_mangle)]
pub unsafe extern "C" fn hv_new(
    type_: *mut PyTypeObject,
    args: *mut PyObject,
    kwds: *mut PyObject,
) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mut root: *mut PyObject = null_mut();
        let mut heapdefs: *mut PyObject = null_mut();
        let kwlist = [c"root".as_ptr(), c"heapdefs".as_ptr(), null()];
        if py::PyArg_ParseTupleAndKeywords(
            args,
            kwds,
            c"OO!:hv_new".as_ptr(),
            kwlist.as_ptr(),
            &mut root as *mut *mut PyObject,
            &raw mut py::PyTuple_Type,
            &mut heapdefs as *mut *mut PyObject,
        ) == 0
        {
            return null_mut();
        }
        NyHeapView_SubTypeNew(type_, root, heapdefs.cast())
    })
}
check_sig!(hv_new: unsafe extern "C" fn(*mut PyTypeObject, *mut PyObject, *mut PyObject) -> *mut PyObject);

/// Parse the single `type` argument shared by the two register methods.
unsafe fn parse_type_arg(args: *mut PyObject, kwds: *mut PyObject) -> Option<*mut PyTypeObject> {
    let mut type_: *mut PyTypeObject = null_mut();
    let kwlist = [c"type".as_ptr(), null()];
    let ok = py::PyArg_ParseTupleAndKeywords(
        args,
        kwds,
        c"O!:register_hiding_type".as_ptr(),
        kwlist.as_ptr(),
        &raw mut py::PyType_Type,
        &mut type_ as *mut *mut PyTypeObject,
    );
    (ok != 0).then_some(type_)
}

/// Look up (or create) the ExtraType of `type_`, failing if it already has a
/// hiding registration. Returns None with an exception set on failure.
/// (Ny_BEGIN_CRITICAL_SECTION is a no-op on the GIL build.)
unsafe fn unregistered_extra_type(
    hv: *mut NyHeapViewObject,
    type_: *mut PyTypeObject,
    already_msg: &std::ffi::CStr,
) -> Option<*mut ExtraType> {
    let xt = hv_extra_type(hv, type_);
    if xt == &raw mut xt_error {
        return None;
    }
    let code = (*xt).xt_trav_code as u32;
    if code == XT_HE || code == XT_HI {
        py::PyErr_SetString(py::PyExc_ValueError, already_msg.as_ptr());
        return None;
    }
    Some(xt)
}

/// `HV.register__hiding_tag__type(type)`
#[cfg_attr(ported = "hv_register__hiding_tag__type", no_mangle)]
pub unsafe extern "C" fn hv_register__hiding_tag__type(
    hv: *mut NyHeapViewObject,
    args: *mut PyObject,
    kwds: *mut PyObject,
) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let Some(type_) = parse_type_arg(args, kwds) else {
            return null_mut();
        };
        let offs = hv_get_member_offset(type_, c"_hiding_tag_".as_ptr() as *mut c_char);
        if offs == -1 {
            py::PyErr_SetString(
                py::PyExc_ValueError,
                c"register__hiding_tag__type: type has no '_hiding_tag_' slot".as_ptr(),
            );
            return null_mut();
        }
        let Some(xt) = unregistered_extra_type(
            hv,
            type_,
            c"register__hiding_tag__type: type is already registered",
        ) else {
            return null_mut();
        };
        (*xt).xt_he_traverse = (*xt).xt_traverse;
        (*xt).xt_he_xt = xt;
        (*xt).xt_he_offs = offs;
        (*xt).xt_traverse = Some(xt_he_traverse);
        (*xt).xt_trav_code = XT_HE as c_int;
        py::Py_NewRef(py::Py_None())
    })
}
check_sig!(hv_register__hiding_tag__type: MethodKw);

/// `HV.register_hidden_exact_type(type)`
#[cfg_attr(ported = "hv_register_hidden_exact_type", no_mangle)]
pub unsafe extern "C" fn hv_register_hidden_exact_type(
    hv: *mut NyHeapViewObject,
    args: *mut PyObject,
    kwds: *mut PyObject,
) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let Some(type_) = parse_type_arg(args, kwds) else {
            return null_mut();
        };
        let Some(xt) = unregistered_extra_type(
            hv,
            type_,
            c"register_hidden_exact_type: type is already registered",
        ) else {
            return null_mut();
        };
        (*xt).xt_traverse = Some(xt_no_traverse);
        (*xt).xt_trav_code = XT_HI as c_int;
        py::Py_NewRef(py::Py_None())
    })
}
check_sig!(hv_register_hidden_exact_type: MethodKw);

/// Traversal for types registered with register_hidden_exact_type: visit nothing.
#[cfg_attr(ported = "xt_no_traverse", no_mangle)]
pub unsafe extern "C" fn xt_no_traverse(
    _xt: *mut ExtraType,
    _obj: *mut PyObject,
    _visit: visitproc,
    _arg: *mut c_void,
) -> c_int {
    0
}
check_sig!(xt_no_traverse: Traverse);

/// Traversal for types with a `_hiding_tag_` slot: skip the object if its tag
/// is the view's hiding tag, else use the type's own traversal.
#[cfg_attr(ported = "xt_he_traverse", no_mangle)]
pub unsafe extern "C" fn xt_he_traverse(
    xt: *mut ExtraType,
    obj: *mut PyObject,
    visit: visitproc,
    arg: *mut c_void,
) -> c_int {
    ffi_guard(|| unsafe {
        let hv = (*xt).xt_hv;
        let phe = obj.cast::<u8>().offset((*xt).xt_he_offs).cast::<*mut PyObject>();
        if *phe == (*hv)._hiding_tag_ {
            return 0;
        }
        let inner = (*xt).xt_he_traverse.expect("xt_he_traverse is NULL");
        inner(xt, obj, visit, arg)
    })
}
check_sig!(xt_he_traverse: Traverse);

// ---------------------------------------------------------------------------
// Heap traversal entry points
// ---------------------------------------------------------------------------

use crate::stw::{StackNodeSet, StopWorld, WorkList};

type Method = unsafe extern "C" fn(*mut NyHeapViewObject, *mut PyObject) -> *mut PyObject;

/// Cast a Rust visit callback taking a typed argument to the C `visitproc`.
macro_rules! as_visitproc {
    ($f:expr, $arg:ty) => {
        Some(std::mem::transmute::<
            unsafe extern "C" fn(*mut PyObject, *mut $arg) -> c_int,
            unsafe extern "C" fn(*mut PyObject, *mut c_void) -> c_int,
        >($f))
    };
}

/// Owned reference that is released on drop (Py_CLEAR at scope exit).
struct Owned(*mut PyObject);

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { py::Py_XDECREF(self.0) };
    }
}

#[repr(C)]
struct HeapTravArg {
    hv: *mut NyHeapViewObject,
    visited: *mut NyNodeSetObject,
    to_visit: *mut WorkList,
}

unsafe extern "C" fn hv_heap_rec(obj: *mut PyObject, ta: *mut HeapTravArg) -> c_int {
    let ta = &mut *ta;
    // Detect a NULL metatype before hv_is_obj_hidden() introspects the type,
    // so the walk raises instead of segfaulting.
    let type_ = py::Py_TYPE(obj);
    if py::Py_TYPE(type_.cast()).is_null() {
        hv_set_null_metatype_error(type_);
        return -1;
    }
    let hidden = hv_is_obj_hidden(ta.hv, obj);
    if hidden == -1 {
        return -1;
    }
    if hidden != 0 && type_ != (*(*ta.hv).ms).RootState_Type {
        return 0;
    }
    let r = NyNodeSet_setobj(ta.visited, obj);
    if r != 0 {
        return if r < 0 { r } else { 0 };
    }
    (*ta.to_visit).push(obj)
}

/// `HV.heap() -> NodeSet`: all visible objects reachable from the root.
#[cfg_attr(ported = "hv_heap", no_mangle)]
pub unsafe extern "C" fn hv_heap(self_: *mut NyHeapViewObject, _args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let _world = StopWorld::new();
        let mut to_visit = WorkList::new();
        let mut ta = HeapTravArg { hv: self_, visited: null_mut(), to_visit: &mut to_visit };
        let ok = (|| {
            if to_visit.init((*self_).ms) == -1 {
                return false;
            }
            ta.visited = hv_mutnodeset_new(self_);
            if ta.visited.is_null() {
                return false;
            }
            let rec = as_visitproc!(hv_heap_rec, HeapTravArg);
            let ta_ptr: *mut c_void = (&raw mut ta).cast();
            if !(*self_).root.is_null() && hv_heap_rec((*self_).root, &mut ta) == -1 {
                return false;
            }
            while to_visit.len() > 0 {
                let obj = to_visit.pop();
                if obj.is_null() || hv_std_traverse(self_, obj, rec, ta_ptr) == -1 {
                    return false;
                }
            }
            if hv_cleanup_mutset(self_, ta.visited) == -1 {
                return false;
            }
            let len = py::PyObject_Length((*self_).static_types);
            if len == -1 {
                return false;
            }
            len != 0 || hv_update_static_types(self_, ta.visited.cast()) != -1
        })();
        if ok {
            ta.visited.cast()
        } else {
            py::Py_XDECREF(ta.visited.cast());
            null_mut()
        }
    })
}
check_sig!(hv_heap: Method);

#[repr(C)]
struct SalArg {
    hv: *mut NyHeapViewObject,
    sum: isize,
}

unsafe extern "C" fn hv_indisize_sum_rec(obj: *mut PyObject, ta: *mut SalArg) -> c_int {
    let raw_size = hv_std_size((*ta).hv, obj);
    if raw_size == usize::MAX {
        return -1;
    }
    (*ta).sum = (*ta).sum.wrapping_add(raw_size as isize);
    0
}

/// `HV.indisize_sum(S:iterable) -> int`
#[cfg_attr(ported = "hv_indisize_sum", no_mangle)]
pub unsafe extern "C" fn hv_indisize_sum(self_: *mut NyHeapViewObject, arg: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mat = iterable_materialize((*self_).ms, arg);
        if mat.is_null() {
            return null_mut();
        }
        let _mat = Owned(mat);
        let mut ta = SalArg { hv: self_, sum: 0 };
        if iterable_iterate(
            (*self_).ms,
            mat,
            as_visitproc!(hv_indisize_sum_rec, SalArg),
            (&raw mut ta).cast(),
        ) == -1
        {
            return null_mut();
        }
        py::PyLong_FromSsize_t(ta.sum)
    })
}
check_sig!(hv_indisize_sum: Method);

const NUM_RELA: usize = NYHR_LIMIT as usize;

#[repr(C)]
struct RelateVisitArg {
    hr: NyHeapRelate, // must be first: the callback gets &hr
    err: c_int,
    relas: [*mut PyObject; NUM_RELA],
}

unsafe extern "C" fn hv_relate_visit(relatype: u32, relator: *mut PyObject, arg: *mut NyHeapRelate) -> c_int {
    let arg = &mut *arg.cast::<RelateVisitArg>();
    arg.err = -1;
    let relator = if relator.is_null() {
        if !py::PyErr_Occurred().is_null() {
            return -1;
        }
        py::Py_NewRef(py::Py_None())
    } else {
        relator // the callee passes a new reference
    };
    let _relator = Owned(relator);
    if relatype as usize >= NUM_RELA {
        py::PyErr_SetString(py::PyExc_SystemError, c"conf_relate_visit: invalid relation type".as_ptr());
        return arg.err;
    }
    let slot = &mut arg.relas[relatype as usize];
    if slot.is_null() {
        *slot = py::PyList_New(0);
        if slot.is_null() {
            return arg.err;
        }
    }
    arg.err = py::PyList_Append(*slot, relator);
    arg.err
}

/// `HV.relate(src, tgt)`: tuple of NYHR_LIMIT tuples of relators.
#[cfg_attr(ported = "hv_relate", no_mangle)]
pub unsafe extern "C" fn hv_relate(self_: *mut NyHeapViewObject, args: *mut PyObject, kwds: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mut crva = RelateVisitArg {
            hr: NyHeapRelate {
                flags: 0,
                hv: self_.cast(),
                src: null_mut(),
                tgt: null_mut(),
                visit: Some(hv_relate_visit),
            },
            err: 0,
            relas: [null_mut(); NUM_RELA],
        };
        let kwlist = [c"src".as_ptr(), c"tgt".as_ptr(), null()];
        if py::PyArg_ParseTupleAndKeywords(
            args,
            kwds,
            c"OO:relate".as_ptr(),
            kwlist.as_ptr(),
            &mut crva.hr.src as *mut *mut PyObject,
            &mut crva.hr.tgt as *mut *mut PyObject,
        ) == 0
        {
            return null_mut();
        }
        let res = {
            let _world = StopWorld::new();
            build_relate_result(&mut crva)
        };
        for r in crva.relas {
            py::Py_XDECREF(r);
        }
        res
    })
}
check_sig!(hv_relate: MethodKw);

unsafe fn build_relate_result(crva: &mut RelateVisitArg) -> *mut PyObject {
    if hv_std_relate(&mut crva.hr) == -1 || crva.err != 0 {
        return null_mut();
    }
    let res = py::PyTuple_New(NUM_RELA as isize);
    if res.is_null() {
        return null_mut();
    }
    for (i, &rela) in crva.relas.iter().enumerate() {
        let x = if rela.is_null() { py::PyTuple_New(0) } else { py::PyList_AsTuple(rela) };
        if x.is_null() {
            py::Py_DECREF(res);
            return null_mut();
        }
        py::PyTuple_SetItem(res, i as isize, x);
    }
    res
}

#[repr(C)]
struct RelimgArg {
    hv: *mut NyHeapViewObject,
    hs: *mut NyNodeSetObject,
}

unsafe extern "C" fn hv_ss_visit(obj: *mut PyObject, hs: *mut NyNodeSetObject) -> c_int {
    if NyNodeSet_setobj(hs, obj) == -1 {
        -1
    } else {
        0
    }
}

unsafe extern "C" fn hv_relimg_trav(obj: *mut PyObject, ta: *mut RelimgArg) -> c_int {
    hv_std_traverse((*ta).hv, obj, as_visitproc!(hv_ss_visit, NyNodeSetObject), (*ta).hs.cast())
}

/// `HV.relimg(S:iterable) -> NodeSet`: objects directly referred to from S.
#[cfg_attr(ported = "hv_relimg", no_mangle)]
pub unsafe extern "C" fn hv_relimg(hv: *mut NyHeapViewObject, s: *mut PyObject) -> *mut NyNodeSetObject {
    ffi_guard(|| unsafe {
        let mat = iterable_materialize((*hv).ms, s);
        if mat.is_null() {
            return null_mut();
        }
        let _mat = Owned(mat);
        let _world = StopWorld::new();
        let mut ta = RelimgArg { hv, hs: hv_mutnodeset_new(hv) };
        if ta.hs.is_null() {
            return null_mut();
        }
        if iterable_iterate((*hv).ms, mat, as_visitproc!(hv_relimg_trav, RelimgArg), (&raw mut ta).cast()) == -1
            || hv_cleanup_mutset(hv, ta.hs) == -1
        {
            py::Py_DECREF(ta.hs.cast());
            return null_mut();
        }
        ta.hs
    })
}
check_sig!(hv_relimg: unsafe extern "C" fn(*mut NyHeapViewObject, *mut PyObject) -> *mut NyNodeSetObject);

/// Setter of `HV.limitframe` (frame or None).
#[cfg_attr(ported = "hv_set_limitframe", no_mangle)]
pub unsafe extern "C" fn hv_set_limitframe(self_: *mut NyHeapViewObject, arg: *mut PyObject, _unused: *mut c_void) -> c_int {
    ffi_guard(|| unsafe {
        let orf = (*self_).limitframe;
        if arg.is_null() || arg == py::Py_None() {
            (*self_).limitframe = null_mut();
        } else if py::PyFrame_Check(arg) != 0 {
            (*self_).limitframe = py::Py_NewRef(arg);
        } else {
            py::PyErr_SetString(py::PyExc_TypeError, c"set_limitframe: frame or None expected".as_ptr());
            return -1;
        }
        py::Py_XDECREF(orf);
        0
    })
}
check_sig!(hv_set_limitframe: unsafe extern "C" fn(*mut NyHeapViewObject, *mut PyObject, *mut c_void) -> c_int);

/// Getter of `HV.limitframe`.
#[cfg_attr(ported = "hv_get_limitframe", no_mangle)]
pub unsafe extern "C" fn hv_get_limitframe(self_: *mut NyHeapViewObject, _unused: *mut c_void) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let r = (*self_).limitframe;
        py::Py_NewRef(if r.is_null() { py::Py_None() } else { r })
    })
}
check_sig!(hv_get_limitframe: unsafe extern "C" fn(*mut NyHeapViewObject, *mut c_void) -> *mut PyObject);

// ---------------------------------------------------------------------------
// update_referrers
// ---------------------------------------------------------------------------

#[repr(C)]
struct RetaTravArg {
    hv: *mut NyHeapViewObject,
    rg: *mut NyNodeGraphObject,
    to_visit: *mut WorkList,
}

unsafe extern "C" fn rg_rec(obj: *mut PyObject, ta: *mut RetaTravArg) -> c_int {
    let ta = &mut *ta;
    if obj == ta.rg.cast() || obj == (*ta.hv).root {
        return 0;
    }
    (*ta.to_visit).push(obj)
}

/// `HV.update_referrers(X:NodeGraph, Y:NodeSet)`: add to X the inverted edges
/// of every path from the root to a node in Y.
#[cfg_attr(ported = "hv_update_referrers", no_mangle)]
pub unsafe extern "C" fn hv_update_referrers(self_: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms = (*self_).ms;
        let mut rg: *mut NyNodeGraphObject = null_mut();
        let mut targetset: *mut NyNodeSetObject = null_mut();
        if py::PyArg_ParseTuple(
            args,
            c"O!O!:update_referrers".as_ptr(),
            (*ms).NodeGraph_Type,
            &mut rg as *mut _,
            (*(*ms).nodeset_exports).nodeset_type,
            &mut targetset as *mut _,
        ) == 0
        {
            return null_mut();
        }
        let sentinel = py::_PyObject_New(&raw mut py::PyBaseObject_Type);
        if sentinel.is_null() {
            return null_mut();
        }
        let _sentinel = Owned(sentinel);
        let ok = {
            let _world = StopWorld::new();
            let mut markset = StackNodeSet::new();
            let mut outset = StackNodeSet::new();
            let mut trace_set = StackNodeSet::new();
            let mut to_visit = WorkList::new();
            let mut trace_stack = WorkList::new();
            let mut trace_res = WorkList::new();
            let mut ta = RetaTravArg { hv: self_, rg, to_visit: &mut to_visit };
            update_referrers(
                &mut ta,
                targetset,
                sentinel,
                [&mut markset, &mut outset, &mut trace_set],
                &mut trace_stack,
                &mut trace_res,
            )
        };
        if ok {
            py::Py_NewRef(py::Py_None())
        } else {
            null_mut()
        }
    })
}
check_sig!(hv_update_referrers: Method);

unsafe fn update_referrers(
    ta: &mut RetaTravArg,
    targetset: *mut NyNodeSetObject,
    sentinel: *mut PyObject,
    [markset, outset, trace_set]: [&mut StackNodeSet; 3],
    trace_stack: &mut WorkList,
    trace_res: &mut WorkList,
) -> bool {
    let ms = (*ta.hv).ms;
    let to_visit = &mut *ta.to_visit;
    if markset.init(ms) == -1
        || outset.init(ms) == -1
        || trace_set.init(ms) == -1
        || to_visit.init(ms) == -1
        || trace_stack.init(ms) == -1
        || trace_res.init(ms) == -1
    {
        return false;
    }
    let (markset, outset, trace_set) = (markset.as_ptr(), outset.as_ptr(), trace_set.as_ptr());
    let root = (*ta.hv).root;
    if !root.is_null() && to_visit.push(root) == -1 {
        return false;
    }
    let is_target_of = |obj: *mut PyObject| -> c_int {
        if targetset.is_null() {
            (obj != root) as c_int
        } else {
            NyNodeSet_hasobj(targetset, obj)
        }
    };
    while to_visit.len() > 0 {
        let obj = to_visit.pop();
        if obj.is_null() {
            return false;
        }
        if obj == sentinel {
            // Recurse out
            let last_obj = trace_stack.pop();
            let last_res = trace_res.pop();
            if last_obj.is_null() || last_res.is_null() {
                return false;
            }
            if NyNodeSet_clrobj(trace_set, last_obj) == -1 {
                return false;
            }
            if last_res == py::Py_True() {
                if PyUnstable_Object_IsUniquelyReferenced(last_obj) == 0
                    && NyNodeSet_setobj(outset, last_obj) == -1
                {
                    return false;
                }
                if trace_stack.len() > 0 {
                    let last_last_obj = trace_stack.peek();
                    if last_last_obj.is_null()
                        || NyNodeGraph_AddEdge(ta.rg, last_obj, last_last_obj) == -1
                        || trace_res.replace_last(py::Py_True()) == -1
                    {
                        return false;
                    }
                }
            } else if PyUnstable_Object_IsUniquelyReferenced(last_obj) == 0
                && NyNodeSet_setobj(markset, last_obj) == -1
            {
                return false;
            }
        } else {
            // Recurse in
            let mut is_target: c_int = -1;
            let xt = hv_extra_type(ta.hv, py::Py_TYPE(obj));
            if xt == &raw mut xt_error {
                return false;
            }
            if (*xt).xt_trav_code as u32 == XT_NO {
                is_target = is_target_of(obj);
                if is_target == 0 {
                    continue;
                }
                if is_target == -1 {
                    return false;
                }
            }
            match NyNodeSet_hasobj(markset, obj) {
                -1 => return false,
                0 => {}
                _ => continue,
            }
            let in_trace = NyNodeSet_setobj(trace_set, obj);
            if in_trace == -1 {
                return false;
            }
            let no_recurse = if in_trace != 0 { in_trace } else { NyNodeSet_hasobj(outset, obj) };
            if no_recurse == -1 {
                return false;
            }
            let mut do_trace = no_recurse;
            if do_trace == 0 {
                if is_target == -1 {
                    is_target = is_target_of(obj);
                    if is_target == -1 {
                        return false;
                    }
                }
                do_trace = is_target;
            }
            let res = if do_trace != 0 { py::Py_True() } else { py::Py_False() };
            if trace_stack.push(obj) == -1 || trace_res.push(res) == -1 || to_visit.push(sentinel) == -1 {
                return false;
            }
            if no_recurse == 0
                && xt_traverse(xt, obj, as_visitproc!(rg_rec, RetaTravArg), (ta as *mut RetaTravArg).cast()) == -1
            {
                return false;
            }
        }
    }
    true
}
