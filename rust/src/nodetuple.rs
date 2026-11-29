//! NodeTuple (src/heapy/hv_cli_and.c): the kinds of the AND classifier, a
//! tuple compared and hashed by the addresses of its items.
//!
//! A var-sized `tuple` subtype cannot be a pyclass, so this is a raw type
//! made from a spec; its slots are the only C-ABI functions here.

use std::ffi::{c_int, c_uint, c_void};
use std::mem::{offset_of, size_of};
use std::ptr::null_mut;

use pyo3::ffi as py;
use pyo3::ffi::{PyObject, Py_hash_t};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::PyType;

use crate::ffi::PyTupleObject;
use crate::guard::ffi_guard;

static TYPE: PyOnceLock<Py<PyType>> = PyOnceLock::new();

/// The NodeTuple type, created on first use.
pub fn nodetuple_type(py: Python<'_>) -> PyResult<&Bound<'_, PyType>> {
    TYPE.get_or_try_init(py, || {
        struct Spec(py::PyType_Spec, [py::PyType_Slot; 6]);
        let mut spec = Spec(
            py::PyType_Spec {
                name: c"guppy.heapy.heapyc.NodeTuple".as_ptr(),
                basicsize: offset_of!(PyTupleObject, ob_item) as c_int,
                itemsize: size_of::<*mut PyObject>() as c_int,
                flags: (py::Py_TPFLAGS_DEFAULT
                    | py::Py_TPFLAGS_IMMUTABLETYPE
                    | py::Py_TPFLAGS_HAVE_GC
                    | py::Py_TPFLAGS_DISALLOW_INSTANTIATION
                    | py::Py_TPFLAGS_BASETYPE) as c_uint,
                slots: null_mut(),
            },
            [
                py::PyType_Slot { slot: py::Py_tp_hash, pfunc: nodetuple_hash as *mut c_void },
                py::PyType_Slot {
                    slot: py::Py_tp_doc,
                    pfunc: c"Tuple with comparison based on addresses on the elements.\n".as_ptr() as *mut c_void,
                },
                py::PyType_Slot { slot: py::Py_tp_traverse, pfunc: nodetuple_traverse as *mut c_void },
                py::PyType_Slot { slot: py::Py_tp_richcompare, pfunc: nodetuple_richcompare as *mut c_void },
                py::PyType_Slot { slot: py::Py_tp_free, pfunc: py::PyObject_GC_Del as *mut c_void },
                py::PyType_Slot { slot: 0, pfunc: null_mut() },
            ],
        );
        spec.0.slots = spec.1.as_mut_ptr();
        let base = py.get_type::<pyo3::types::PyTuple>();
        // SAFETY: CPython copies what it needs from the spec.
        let t = unsafe { Bound::from_owned_ptr_or_err(py, py::PyType_FromSpecWithBases(&mut spec.0, base.as_ptr()))? };
        Ok(t.cast_into::<PyType>()?.unbind())
    })
    .map(|t| t.bind(py))
}

/// A NodeTuple of the given items.
pub fn nodetuple_new<'py>(py: Python<'py>, items: Vec<Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    let t = nodetuple_type(py)?;
    // SAFETY: a new GC tuple of the NodeTuple type, filled with new
    // references before it is tracked.
    unsafe {
        let op = crate::ffi::_PyObject_GC_NewVar(t.as_type_ptr(), items.len() as isize).cast::<PyTupleObject>();
        if op.is_null() {
            return Err(PyErr::fetch(py));
        }
        let slots = (*op).ob_item.as_mut_ptr();
        for (i, item) in items.into_iter().enumerate() {
            *slots.add(i) = item.into_ptr();
        }
        py::PyObject_GC_Track(op.cast());
        Ok(Bound::from_owned_ptr(py, op.cast()))
    }
}

/// The items of a tuple.
///
/// # Safety
/// `t` must be a live tuple.
unsafe fn items<'a>(t: *mut PyObject) -> &'a [*mut PyObject] {
    // SAFETY: per the contract.
    unsafe {
        let t = t.cast::<PyTupleObject>();
        std::slice::from_raw_parts((*t).ob_item.as_ptr(), py::Py_SIZE(t.cast()) as usize)
    }
}

/// tp_hash: combines the item addresses.
unsafe extern "C" fn nodetuple_hash(v: *mut PyObject) -> Py_hash_t {
    // SAFETY: v is a NodeTuple.
    let items = unsafe { items(v) };
    let mut x: Py_hash_t = 0x436587;
    for &p in items {
        x = 1000003_isize.wrapping_mul(x) ^ (p as Py_hash_t);
    }
    x ^= items.len() as Py_hash_t;
    if x == -1 {
        -2
    } else {
        x
    }
}

/// tp_richcompare: lexicographic on item addresses, then length.
unsafe extern "C" fn nodetuple_richcompare(v: *mut PyObject, w: *mut PyObject, op: c_int) -> *mut PyObject {
    // SAFETY: called by CPython with the GIL held, v a NodeTuple; w is
    // only read as a tuple after the type check.
    ffi_guard(|| unsafe {
        let py = Python::assume_attached();
        let t = match nodetuple_type(py) {
            Ok(t) => t.as_type_ptr(),
            Err(e) => {
                e.restore(py);
                return null_mut();
            }
        };
        if py::PyObject_TypeCheck(v, t) == 0 || py::PyObject_TypeCheck(w, t) == 0 {
            return py::Py_NewRef(py::Py_NotImplemented());
        }
        let (vt, wt) = (items(v), items(w));
        if vt.len() != wt.len() {
            // The common case, for dict lookup which is the intended use.
            if op == py::Py_EQ {
                return crate::util::py_bool(false);
            } else if op == py::Py_NE {
                return crate::util::py_bool(true);
            }
        }
        // First index where the items differ; else compare the lengths.
        let (vi, wi) = match vt.iter().zip(wt).find(|(a, b)| a != b) {
            Some((&a, &b)) => (a as isize, b as isize),
            None => (vt.len() as isize, wt.len() as isize),
        };
        let cmp = match op {
            py::Py_LT => vi < wi,
            py::Py_LE => vi <= wi,
            py::Py_EQ => vi == wi,
            py::Py_NE => vi != wi,
            py::Py_GT => vi > wi,
            py::Py_GE => vi >= wi,
            _ => return null_mut(), // cannot happen
        };
        crate::util::py_bool(cmp)
    })
}

/// tp_traverse: its type, then the tuple items.
unsafe extern "C" fn nodetuple_traverse(o: *mut PyObject, visit: py::visitproc, arg: *mut c_void) -> c_int {
    // SAFETY: called by CPython on a live NodeTuple.
    unsafe {
        let r = visit(py::Py_TYPE(o).cast(), arg);
        if r != 0 {
            return r;
        }
        (py::PyTuple_Type.tp_traverse.expect("tuple without tp_traverse"))(o, visit, arg)
    }
}
