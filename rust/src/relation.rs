//! Relation objects (from src/heapy/hv_cli_rel.c); the type object and the
//! inrel classifier are still in C.

use std::ffi::{c_int, CString};
use std::ptr::{null, null_mut};

use pyo3_ffi as py;
use pyo3_ffi::{PyObject, PyTypeObject, Py_hash_t};

// InRelObject is defined in port.h (shared with the C callbacks).
const _: () = assert!(std::mem::offset_of!(InRelObject, hv) == TUPLELIKE_ITEMS);

use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::util::{new_ref, py_bool, tuplelike_new, TUPLELIKE_ITEMS};

/// `Relation(kind, relator)`: tp_new.
#[cfg_attr(ported = "rel_new", no_mangle)]
pub unsafe extern "C" fn rel_new(type_: *mut PyTypeObject, args: *mut PyObject, kwds: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mut kind: c_int = 0;
        let mut relator: *mut PyObject = null_mut();
        let kwlist = [c"kind".as_ptr(), c"relator".as_ptr(), null()];
        if py::PyArg_ParseTupleAndKeywords(
            args,
            kwds,
            c"iO:rel_new".as_ptr(),
            kwlist.as_ptr(),
            &mut kind as *mut c_int,
            &mut relator as *mut *mut PyObject,
        ) == 0
        {
            return null_mut();
        }
        if !(0 < kind && kind < NYHR_LIMIT as c_int) {
            let msg = CString::new(format!(
                "rel_new: Invalid relation kind: {kind}, must be > 0 and < {NYHR_LIMIT}."
            ))
            .unwrap();
            py::PyErr_SetString(py::PyExc_ValueError, msg.as_ptr());
            return null_mut();
        }
        NyRelation_SubTypeNew(type_, kind, relator)
    })
}
check_sig!(rel_new: unsafe extern "C" fn(*mut PyTypeObject, *mut PyObject, *mut PyObject) -> *mut PyObject);

/// tp_hash: hash of the relator mixed with the kind.
#[cfg_attr(ported = "rel_hash", no_mangle)]
pub unsafe extern "C" fn rel_hash(op: *mut NyRelationObject) -> Py_hash_t {
    ffi_guard(|| unsafe {
        let x = py::PyObject_Hash((*op).relator);
        if x == -1 {
            return -1;
        }
        match x ^ (*op).kind as Py_hash_t {
            -1 => -2,
            x => x,
        }
    })
}
check_sig!(rel_hash: unsafe extern "C" fn(*mut NyRelationObject) -> Py_hash_t);

/// tp_richcompare: by kind, then by relator.
#[cfg_attr(ported = "rel_richcompare", no_mangle)]
pub unsafe extern "C" fn rel_richcompare(v: *mut PyObject, w: *mut PyObject, op: c_int) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms: *mut HeapycState = NyType_AssertModuleState(py::Py_TYPE(v), &raw mut heapyc_def).cast();
        if py::PyObject_TypeCheck(v, (*ms).Relation_Type) == 0 || py::PyObject_TypeCheck(w, (*ms).Relation_Type) == 0 {
            return py::Py_NewRef(py::Py_NotImplemented());
        }
        let (vr, wr) = (&*v.cast::<NyRelationObject>(), &*w.cast::<NyRelationObject>());
        if vr.kind != wr.kind {
            let (a, b) = (vr.kind, wr.kind);
            let cmp = match op {
                py::Py_LT => a < b,
                py::Py_LE => a <= b,
                py::Py_EQ => a == b,
                py::Py_NE => a != b,
                py::Py_GT => a > b,
                py::Py_GE => a >= b,
                _ => return null_mut(), // cannot happen
            };
            return py_bool(cmp);
        }
        py::PyObject_RichCompare(vr.relator, wr.relator, op)
    })
}
check_sig!(rel_richcompare: unsafe extern "C" fn(*mut PyObject, *mut PyObject, c_int) -> *mut PyObject);

/// `HV.cli_inrel(referrers, memokind, memorel, memorel_stw)`: classifier by
/// incoming relations.
#[cfg_attr(ported = "hv_cli_inrel", no_mangle)]
pub unsafe extern "C" fn hv_cli_inrel(hv: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms = (*hv).ms;
        let mut rg: *mut NyNodeGraphObject = null_mut();
        let mut memokind: *mut PyObject = null_mut();
        let mut memorel: *mut PyObject = null_mut();
        let mut memorel_stw: *mut PyObject = null_mut();
        let dict = &raw mut py::PyDict_Type;
        if py::PyArg_ParseTuple(
            args,
            c"O!O!O!O!:cli_inrel".as_ptr(),
            (*ms).NodeGraph_Type,
            &mut rg as *mut _,
            dict,
            &mut memokind as *mut _,
            dict,
            &mut memorel as *mut _,
            dict,
            &mut memorel_stw as *mut _,
        ) == 0
        {
            return null_mut();
        }
        let s = tuplelike_new::<InRelObject>();
        if s.is_null() {
            return null_mut();
        }
        (*s).hv = new_ref(hv);
        (*s).rg = new_ref(rg);
        (*s).memokind = py::Py_NewRef(memokind);
        (*s).memorel = py::Py_NewRef(memorel);
        (*s).memorel_stw = py::Py_NewRef(memorel_stw);
        // A relation object reused for lookups; kind and relator change.
        (*s).rel = NyRelation_New(ms, 1, py::Py_None());
        let r = if (*s).rel.is_null() {
            null_mut()
        } else {
            NyObjectClassifier_New(ms, s.cast(), &raw mut HV_CLI_INREL_DEF)
        };
        py::Py_DECREF(s.cast());
        r
    })
}
check_sig!(hv_cli_inrel: crate::hv_cli::CliCtor);

// ---- Relation construction and type slots ----------------------------------

type Visit = Option<unsafe extern "C" fn(*mut PyObject, *mut std::ffi::c_void) -> c_int>;

#[cfg_attr(ported = "NyRelation_SubTypeNew", no_mangle)]
pub unsafe extern "C" fn NyRelation_SubTypeNew(type_: *mut PyTypeObject, kind: c_int, relator: *mut PyObject) -> *mut PyObject {
    let rel = ((*type_).tp_alloc.expect("Relation type without tp_alloc"))(type_, 1).cast::<NyRelationObject>();
    if rel.is_null() {
        return null_mut();
    }
    (*rel).kind = kind;
    (*rel).relator = py::Py_NewRef(if relator.is_null() { py::Py_None() } else { relator });
    rel.cast()
}
check_sig!(NyRelation_SubTypeNew: unsafe extern "C" fn(*mut PyTypeObject, c_int, *mut PyObject) -> *mut PyObject);

#[cfg_attr(ported = "NyRelation_New", no_mangle)]
pub unsafe extern "C" fn NyRelation_New(ms: *mut HeapycState, kind: c_int, relator: *mut PyObject) -> *mut NyRelationObject {
    NyRelation_SubTypeNew((*ms).Relation_Type, kind, relator).cast()
}
check_sig!(NyRelation_New: unsafe extern "C" fn(*mut HeapycState, c_int, *mut PyObject) -> *mut NyRelationObject);

#[cfg_attr(ported = "rel_dealloc", no_mangle)]
pub unsafe extern "C" fn rel_dealloc(op: *mut NyRelationObject) {
    let tp = py::Py_TYPE(op.cast());
    py::PyObject_GC_UnTrack(op.cast());
    rel_clear(op);
    ((*tp).tp_free.expect("Relation type without tp_free"))(op.cast());
    py::Py_DECREF(tp.cast());
}
check_sig!(rel_dealloc: unsafe extern "C" fn(*mut NyRelationObject));

#[cfg_attr(ported = "rel_traverse", no_mangle)]
pub unsafe extern "C" fn rel_traverse(op: *mut NyRelationObject, visit: Visit, arg: *mut std::ffi::c_void) -> c_int {
    visit!(visit, arg, py::Py_TYPE(op.cast()));
    visit!(visit, arg, (*op).relator);
    0
}
check_sig!(rel_traverse: unsafe extern "C" fn(*mut NyRelationObject, Visit, *mut std::ffi::c_void) -> c_int);

#[cfg_attr(ported = "rel_clear", no_mangle)]
pub unsafe extern "C" fn rel_clear(op: *mut NyRelationObject) -> c_int {
    py::Py_XDECREF(std::mem::replace(&mut (*op).relator, null_mut()));
    0
}
check_sig!(rel_clear: unsafe extern "C" fn(*mut NyRelationObject) -> c_int);

// ---- the inrel classifier ------------------------------------------------

use crate::hv_cli::classifier_def;
use crate::stw::StopWorld;
use crate::util::Owned;

/// Relations with these relator types are memoized even while the world is
/// stopped (their hash and equality run no Python code).
unsafe fn inrel_should_memoize_in_stw(rel: *mut NyRelationObject) -> bool {
    let relator = (*rel).relator;
    if relator == py::Py_None() || relator == py::Py_True() || relator == py::Py_False() {
        return true;
    }
    let t = py::Py_TYPE(relator);
    t == &raw mut py::PyBool_Type || t == &raw mut py::PyLong_Type || t == &raw mut py::PyUnicode_Type
}

#[repr(C)]
struct MemoRelArg {
    ms: *mut HeapycState,
    memorel: *mut PyObject,
    memorel_stw: *mut PyObject,
    ns: *mut NyNodeSetObject,
}

unsafe extern "C" fn inrel_visit_memoize_relation(obj: *mut PyObject, arg: *mut MemoRelArg) -> c_int {
    let arg = &*arg;
    if py::PyObject_TypeCheck(obj, (*arg.ms).Relation_Type) == 0 {
        let name = std::ffi::CStr::from_ptr((*py::Py_TYPE(obj)).tp_name).to_string_lossy();
        let msg = CString::new(format!(
            "inrel_visit_memoize_relation: can only memoize relation (not \"{name:.200}\")"
        ))
        .unwrap();
        py::PyErr_SetString(py::PyExc_TypeError, msg.as_ptr());
        return -1;
    }
    let memorel = if inrel_should_memoize_in_stw(obj.cast()) { arg.memorel_stw } else { arg.memorel };
    let mut mrel: *mut PyObject = null_mut();
    if PyDict_SetDefaultRef(memorel, obj, obj, &mut mrel) == -1 {
        return -1;
    }
    let mrel = Owned(mrel);
    if NyNodeSet_setobj(arg.ns, mrel.0) == -1 {
        -1
    } else {
        0
    }
}

/// Memoize a kind whose relations are already memoized.
unsafe fn inrel_fast_memoized_kind(self_: *mut InRelObject, kind: *mut PyObject) -> *mut PyObject {
    let mut result: *mut PyObject = null_mut();
    if PyDict_SetDefaultRef((*self_).memokind, kind, kind, &mut result) == -1 {
        return null_mut();
    }
    result
}

unsafe extern "C" fn hv_cli_inrel_memoized_kind(ms: *mut HeapycState, self_: *mut InRelObject, kind: *mut PyObject) -> *mut PyObject {
    let mat = iterable_materialize(ms, kind);
    if mat.is_null() {
        return null_mut();
    }
    let _mat = Owned(mat);
    let mut arg = MemoRelArg {
        ms,
        memorel: (*self_).memorel,
        memorel_stw: (*self_).memorel_stw,
        ns: hv_mutnodeset_new((*self_).hv),
    };
    if arg.ns.is_null() {
        return null_mut();
    }
    let result = if iterable_iterate(ms, mat, as_visitproc!(inrel_visit_memoize_relation, MemoRelArg), (&raw mut arg).cast()) == -1
        || NyNodeSet_be_immutable(&mut arg.ns) == -1
    {
        null_mut()
    } else {
        inrel_fast_memoized_kind(self_, arg.ns.cast())
    };
    py::Py_XDECREF(arg.ns.cast());
    result
}

#[repr(C)]
struct InrelVisitArg {
    hr: NyHeapRelate, // must be first: the visit callback gets &hr
    err: c_int,
    ms: *mut HeapycState,
    relset: *mut NyNodeSetObject,
    rel: *mut NyRelationObject, // reused lookup key; relator is borrowed
    memorel_stw: *mut PyObject,
    has_unsafe: bool,
}

unsafe extern "C" fn hv_cli_inrel_visit(kind: u32, relator: *mut PyObject, arg: *mut NyHeapRelate) -> c_int {
    let arg = &mut *arg.cast::<InrelVisitArg>();
    arg.err = -1;
    let relator = if relator.is_null() {
        if !py::PyErr_Occurred().is_null() {
            return -1;
        }
        py::Py_NewRef(py::Py_None())
    } else {
        relator // a new reference from the relate function
    };
    (*arg.rel).kind = kind as c_int;
    (*arg.rel).relator = relator;
    let rel: *mut PyObject = (|| {
        if inrel_should_memoize_in_stw(arg.rel) {
            let mut rel: *mut PyObject = null_mut();
            if py::PyDict_GetItemRef(arg.memorel_stw, arg.rel.cast(), &mut rel) == -1 {
                return null_mut();
            }
            if rel.is_null() {
                rel = NyRelation_New(arg.ms, kind as c_int, relator).cast();
                if rel.is_null() {
                    return null_mut();
                }
                if py::PyDict_SetItem(arg.memorel_stw, rel, rel) == -1 {
                    py::Py_DECREF(rel);
                    return null_mut();
                }
            }
            rel
        } else {
            arg.has_unsafe = true;
            NyRelation_New(arg.ms, kind as c_int, relator).cast()
        }
    })();
    if !rel.is_null() {
        if NyNodeSet_setobj(arg.relset, rel) != -1 {
            arg.err = 0;
        }
        py::Py_DECREF(rel);
    }
    py::Py_DECREF(relator);
    (*arg.rel).relator = py::Py_None(); // restored without incref, as it was
    arg.err
}

/// The set of relations by which obj's referrers refer to it.
unsafe extern "C" fn hv_cli_inrel_classify(ms: *mut HeapycState, self_: *mut InRelObject, obj: *mut PyObject) -> *mut PyObject {
    let s = &*self_;
    let mut crva = InrelVisitArg {
        hr: NyHeapRelate { flags: 0, hv: s.hv.cast(), src: null_mut(), tgt: obj, visit: Some(hv_cli_inrel_visit) },
        err: 0,
        ms,
        relset: null_mut(),
        rel: s.rel,
        memorel_stw: s.memorel_stw,
        has_unsafe: false,
    };
    let ok = {
        let _world = StopWorld::new();
        // Not a stop-the-world node set: it must hold the temporary
        // relation objects of non-memoized relators.
        crva.relset = hv_mutnodeset_new(s.hv);
        !crva.relset.is_null()
            && (|| {
                let Some(edges) = crate::nodegraph::region(s.rg, obj) else { return false };
                for e in edges {
                    if e.tgt == py::Py_None() {
                        continue;
                    }
                    crva.hr.src = e.tgt;
                    let xt = hv_extra_type(s.hv, py::Py_TYPE(e.tgt));
                    if xt == &raw mut xt_error {
                        return false;
                    }
                    let relate = (*xt).xt_relate.expect("ExtraType without xt_relate");
                    if relate(xt, &mut crva.hr) == -1 || crva.err != 0 {
                        return false;
                    }
                }
                true
            })()
    };
    let result = if ok && NyNodeSet_be_immutable(&mut crva.relset) != -1 {
        if crva.has_unsafe {
            hv_cli_inrel_memoized_kind(ms, self_, crva.relset.cast())
        } else {
            inrel_fast_memoized_kind(self_, crva.relset.cast())
        }
    } else {
        null_mut()
    };
    py::Py_XDECREF(crva.relset.cast());
    result
}

unsafe extern "C" fn hv_cli_inrel_le(_self: *mut PyObject, a: *mut PyObject, b: *mut PyObject) -> c_int {
    py::PyObject_RichCompareBool(a, b, py::Py_LE)
}

static mut HV_CLI_INREL_DEF: NyObjectClassifierDef = classifier_def(
    c"hv_cli_rcs", // sic: the C version has the same name
    c"classifier returning ...",
    classify_fn!(hv_cli_inrel_classify, InRelObject),
    Some(classify_fn!(hv_cli_inrel_memoized_kind, InRelObject)),
    Some(hv_cli_inrel_le),
);
