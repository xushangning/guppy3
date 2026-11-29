//! HeapView methods (from src/heapy/hv.c).

use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};

use pyo3_ffi as py;
use pyo3_ffi::{PyObject, PyTypeObject};

use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::util::Owned;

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

// ---------------------------------------------------------------------------
// Paths and reachability
// ---------------------------------------------------------------------------

#[repr(C)]
struct NETravArg {
    src: *mut PyObject,
    tgt: *mut PyObject,
    ne: isize,
}

unsafe extern "C" fn hv_ne_rec(obj: *mut PyObject, ta: *mut NETravArg) -> c_int {
    if obj == (*ta).tgt {
        (*ta).ne += 1;
    }
    0
}

/// `HV.numedges(src, tgt) -> int`: number of edges from src to tgt.
#[cfg_attr(ported = "hv_numedges", no_mangle)]
pub unsafe extern "C" fn hv_numedges(self_: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mut ta = NETravArg { src: null_mut(), tgt: null_mut(), ne: 0 };
        if py::PyArg_ParseTuple(args, c"OO:numedges".as_ptr(), &mut ta.src as *mut _, &mut ta.tgt as *mut _) == 0 {
            return null_mut();
        }
        let _world = StopWorld::new();
        if hv_std_traverse(self_, ta.src, as_visitproc!(hv_ne_rec, NETravArg), (&raw mut ta).cast()) == -1 {
            return null_mut();
        }
        py::PyLong_FromSsize_t(ta.ne)
    })
}
check_sig!(hv_numedges: Method);

#[repr(C)]
struct RATravArg {
    hv: *mut NyHeapViewObject,
    start: *mut NyNodeSetObject,
    avoid: *mut NyNodeSetObject,
    visited: *mut NyNodeSetObject,
    to_visit: *mut WorkList,
}

/// Visit for `reachable`: skip avoided objects, then visit each once.
unsafe extern "C" fn hv_ra_rec(obj: *mut PyObject, ta: *mut RATravArg) -> c_int {
    let ta = &mut *ta;
    match NyNodeSet_hasobj(ta.avoid, obj) {
        -1 => return -1,
        0 => {}
        _ => return 0,
    }
    match NyNodeSet_setobj(ta.visited, obj) {
        0 => (*ta.to_visit).push(obj),
        r if r < 0 => r,
        _ => 0,
    }
}

/// Visit for `reachable_x`: like hv_ra_rec, but avoided objects are still
/// included in the result (they are only not traversed further).
unsafe extern "C" fn hv_ra_rec_e(obj: *mut PyObject, ta: *mut RATravArg) -> c_int {
    let ta = &mut *ta;
    match NyNodeSet_setobj(ta.visited, obj) {
        0 => {}
        r if r < 0 => return r,
        _ => return 0,
    }
    match NyNodeSet_hasobj(ta.avoid, obj) {
        -1 => -1,
        0 => (*ta.to_visit).push(obj),
        _ => 0,
    }
}

unsafe fn reachable_common(
    self_: *mut NyHeapViewObject,
    args: *mut PyObject,
    kwds: *mut PyObject,
    visit: visitproc,
) -> *mut PyObject {
    let nodeset_type = (*(*(*self_).ms).nodeset_exports).nodeset_type;
    let mut ta = RATravArg {
        hv: self_,
        start: null_mut(),
        avoid: null_mut(),
        visited: null_mut(),
        to_visit: null_mut(),
    };
    let kwlist = [c"start".as_ptr(), c"avoid".as_ptr(), null()];
    if py::PyArg_ParseTupleAndKeywords(
        args,
        kwds,
        c"O!O!:reachable".as_ptr(),
        kwlist.as_ptr(),
        nodeset_type,
        &mut ta.start as *mut _,
        nodeset_type,
        &mut ta.avoid as *mut _,
    ) == 0
    {
        return null_mut();
    }
    let _world = StopWorld::new();
    let mut to_visit = WorkList::new();
    ta.to_visit = &mut to_visit;
    let ta_ptr: *mut c_void = (&raw mut ta).cast();
    let ok = (|| {
        if to_visit.init((*self_).ms) == -1 {
            return false;
        }
        ta.visited = hv_mutnodeset_new(self_);
        if ta.visited.is_null() || NyNodeSet_iterate(ta.start, visit, ta_ptr) == -1 {
            return false;
        }
        while to_visit.len() > 0 {
            let obj = to_visit.pop();
            if obj.is_null() || hv_std_traverse(self_, obj, visit, ta_ptr) == -1 {
                return false;
            }
        }
        hv_cleanup_mutset(self_, ta.visited) != -1
    })();
    if ok {
        ta.visited.cast()
    } else {
        py::Py_XDECREF(ta.visited.cast());
        null_mut()
    }
}

/// `HV.reachable(X, Y) -> NodeSet`: reached from X avoiding Y.
#[cfg_attr(ported = "hv_reachable", no_mangle)]
pub unsafe extern "C" fn hv_reachable(self_: *mut NyHeapViewObject, args: *mut PyObject, kwds: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe { reachable_common(self_, args, kwds, as_visitproc!(hv_ra_rec, RATravArg)) })
}
check_sig!(hv_reachable: MethodKw);

/// `HV.reachable_x(X, Y) -> NodeSet`: as reachable, but objects in Y that
/// are reached are included (not traversed).
#[cfg_attr(ported = "hv_reachable_x", no_mangle)]
pub unsafe extern "C" fn hv_reachable_x(self_: *mut NyHeapViewObject, args: *mut PyObject, kwds: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe { reachable_common(self_, args, kwds, as_visitproc!(hv_ra_rec_e, RATravArg)) })
}
check_sig!(hv_reachable_x: MethodKw);

#[repr(C)]
#[allow(non_snake_case)]
struct ShPathTravArg {
    hv: *mut NyHeapViewObject,
    U: *mut NyNodeSetObject,
    S: *mut NyNodeSetObject,
    V: *mut NyNodeSetObject,
    P: *mut NyNodeGraphObject,
    edgestoavoid: *mut NyNodeGraphObject,
    u: *mut PyObject,
    find_one_flag: c_int,
}

unsafe extern "C" fn hv_shpath_inner(v: *mut PyObject, ta: *mut ShPathTravArg) -> c_int {
    let ta = &mut *ta;
    if !ta.edgestoavoid.is_null() {
        let Some(edges) = crate::nodegraph::region(ta.edgestoavoid, ta.u) else {
            return -1;
        };
        if edges.iter().any(|e| e.tgt == v) {
            return 0;
        }
    }
    match NyNodeSet_hasobj(ta.S, v) {
        -1 => return -1,
        0 => {}
        _ => return 0,
    }
    let r = NyNodeSet_setobj(ta.V, v);
    if r == -1 {
        return -1;
    }
    if (r == 0 || ta.find_one_flag == 0) && NyNodeGraph_AddEdge(ta.P, v, ta.u) == -1 {
        return -1;
    }
    0
}

unsafe extern "C" fn hv_shpath_outer(u: *mut PyObject, ta: *mut ShPathTravArg) -> c_int {
    let t = &mut *ta;
    let own: [*mut PyObject; 6] = [t.hv.cast(), t.S.cast(), t.V.cast(), t.P.cast(), t.edgestoavoid.cast(), t.U.cast()];
    if own.contains(&u) {
        return 0;
    }
    t.u = u;
    hv_std_traverse(t.hv, u, as_visitproc!(hv_shpath_inner, ShPathTravArg), ta.cast())
}

/// `HV.shpathstep(G, U, S[, AvoidEdges, find_one]) -> NodeSet`: one step of
/// the shortest-path search; adds the new edges to G and returns the new
/// frontier.
#[cfg_attr(ported = "hv_shpathstep", no_mangle)]
pub unsafe extern "C" fn hv_shpathstep(self_: *mut NyHeapViewObject, args: *mut PyObject, kwds: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms = (*self_).ms;
        let nodeset_type = (*(*ms).nodeset_exports).nodeset_type;
        let mut ta = ShPathTravArg {
            hv: self_,
            U: null_mut(),
            S: null_mut(),
            V: null_mut(),
            P: null_mut(),
            edgestoavoid: null_mut(),
            u: null_mut(),
            find_one_flag: 0,
        };
        let kwlist = [c"G".as_ptr(), c"U".as_ptr(), c"S".as_ptr(), c"AvoidEdges".as_ptr(), c"find_one".as_ptr(), null()];
        if py::PyArg_ParseTupleAndKeywords(
            args,
            kwds,
            c"O!O!O!|O!i:shpathstep".as_ptr(),
            kwlist.as_ptr(),
            (*ms).NodeGraph_Type,
            &mut ta.P as *mut _,
            nodeset_type,
            &mut ta.U as *mut _,
            nodeset_type,
            &mut ta.S as *mut _,
            (*ms).NodeGraph_Type,
            &mut ta.edgestoavoid as *mut _,
            &mut ta.find_one_flag as *mut c_int,
        ) == 0
        {
            return null_mut();
        }
        if !ta.edgestoavoid.is_null() && (*ta.edgestoavoid).used_size == 0 {
            ta.edgestoavoid = null_mut();
        }
        let _world = StopWorld::new();
        ta.V = hv_mutnodeset_new(self_);
        if ta.V.is_null() {
            return null_mut();
        }
        if NyNodeSet_iterate(ta.U, as_visitproc!(hv_shpath_outer, ShPathTravArg), (&raw mut ta).cast()) == -1 {
            py::Py_DECREF(ta.V.cast());
            return null_mut();
        }
        ta.V.cast()
    })
}
check_sig!(hv_shpathstep: MethodKw);

#[repr(C)]
struct URCOTravArg {
    hv: *mut NyHeapViewObject,
    rg: *mut NyNodeGraphObject,
    retainer: *mut PyObject,
    num: c_int,
}

unsafe extern "C" fn urco_traverse(obj: *mut PyObject, ta: *mut URCOTravArg) -> c_int {
    let ta = &mut *ta;
    match hv_is_obj_hidden(ta.hv, obj) {
        -1 => return -1,
        0 => {}
        _ => return 0,
    }
    if NyNodeGraph_AddEdge(ta.rg, obj, ta.retainer) == -1 {
        return -1;
    }
    ta.num += 1;
    0
}

/// Sets the view's hiding tag to None for the guard's lifetime (borrowed,
/// like the C code) and restores the original on drop.
struct TagOverride(*mut NyHeapViewObject, *mut PyObject);

impl Drop for TagOverride {
    fn drop(&mut self) {
        unsafe { (*self.0)._hiding_tag_ = self.1 };
    }
}

/// `HV.update_referrers_completely(X:NodeGraph)`: rebuild X with the
/// referrers of every object in the heap (experimental).
#[cfg_attr(ported = "hv_update_referrers_completely", no_mangle)]
pub unsafe extern "C" fn hv_update_referrers_completely(self_: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms = (*self_).ms;
        let mut ta = URCOTravArg { hv: self_, rg: null_mut(), retainer: null_mut(), num: 0 };
        if py::PyArg_ParseTuple(args, c"O!:update_referrers_completely".as_ptr(), (*ms).NodeGraph_Type, &mut ta.rg as *mut _) == 0 {
            return null_mut();
        }
        let objects = gc_get_objects(ms);
        if objects.is_null() {
            return null_mut();
        }
        let _objects = Owned(objects);
        let len = py::PyList_Size(objects);
        if len == -1 {
            return null_mut();
        }
        NyNodeGraph_Clear(ta.rg);

        let _world = StopWorld::new();
        let hiding_tag = (*self_)._hiding_tag_;
        (*self_)._hiding_tag_ = py::Py_None();
        let _restore = TagOverride(self_, hiding_tag);
        let nodeset_type = (*(*ms).nodeset_exports).nodeset_type;
        for i in 0..len {
            let retainer = py::PyList_GET_ITEM(objects, i);
            ta.num = 0;
            if retainer == ta.rg.cast() || py::PyObject_TypeCheck(retainer, (*ms).NodeGraph_Type) != 0 {
                continue; // Note 22/11 2004
            }
            ta.retainer = if py::PyObject_TypeCheck(retainer, nodeset_type) != 0
                && (*retainer.cast::<NyNodeSetObject>())._hiding_tag_ == hiding_tag
            {
                py::Py_None()
            } else {
                retainer
            };
            if hv_std_traverse(self_, retainer, as_visitproc!(urco_traverse, URCOTravArg), (&raw mut ta).cast()) == -1 {
                return null_mut();
            }
        }
        py::Py_NewRef(py::Py_None())
    })
}
check_sig!(hv_update_referrers_completely: Method);

/// `HV.delete_extra_type(weakref)`: weak-reference callback that drops the
/// extra type information of a type that is being collected.
#[cfg_attr(ported = "hv_delete_extra_type", no_mangle)]
pub unsafe extern "C" fn hv_delete_extra_type(hv: *mut NyHeapViewObject, wr: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        if py::PyWeakref_CheckRef(wr) == 0 && py::PyWeakref_CheckProxy(wr) == 0 {
            let msg = std::ffi::CString::new(format!(
                "delete_extra_type: argument must be a weak ref, got '{:.50}'",
                std::ffi::CStr::from_ptr((*py::Py_TYPE(wr)).tp_name).to_string_lossy()
            ))
            .unwrap();
            py::PyErr_SetString(py::PyExc_TypeError, msg.as_ptr());
            return null_mut();
        }
        for i in 0..(*hv).xt_size {
            let mut xtp: *mut *mut ExtraType = (*hv).xt_table.add(i);
            while !(*xtp).is_null() {
                let xt = *xtp;
                if (*xt).xt_weak_type == wr {
                    *xtp = (*xt).xt_next;
                    py::Py_XDECREF((*xt).xt_weak_type);
                    (*xt).xt_weak_type = null_mut();
                    py::PyMem_Free(xt.cast());
                    return py::Py_NewRef(py::Py_None());
                }
                xtp = &raw mut (*xt).xt_next;
            }
        }
        let msg = std::ffi::CString::new(format!("delete_extra_type: reference object {wr:p} not found")).unwrap();
        py::PyErr_SetString(py::PyExc_ValueError, msg.as_ptr());
        null_mut()
    })
}
check_sig!(hv_delete_extra_type: Method);

/// `HV.update_dictowners(owners:NodeGraph)`: add an edge from each dict in
/// the heap to its owner (or None).
#[cfg_attr(ported = "hv_update_dictowners", no_mangle)]
pub unsafe extern "C" fn hv_update_dictowners(self_: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mut rg: *mut NyNodeGraphObject = null_mut();
        if py::PyArg_ParseTuple(
            args,
            c"O!:update_dictowners".as_ptr(),
            (*(*self_).ms).NodeGraph_Type,
            &mut rg as *mut _,
        ) == 0
            || hv_cli_dictof_update(self_, rg) == -1
        {
            return null_mut();
        }
        py::Py_NewRef(py::Py_None())
    })
}
check_sig!(hv_update_dictowners: Method);
