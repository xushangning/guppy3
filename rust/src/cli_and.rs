//! The AND classifier and NodeTuple, its kind type (src/heapy/hv_cli_and.c).
//! NodeTuple's type object is still a raw type spec (tables.rs).

use std::ffi::c_int;
use std::ptr::null_mut;

use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::ffi as py;
use pyo3::ffi::{PyObject, Py_hash_t};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};
use pyo3::{PyTraverseError, PyVisit};

use crate::classifier::{expect_classifier, Classify, ObjectClassifier};
use crate::ffi::*;
use crate::guard::ffi_guard;
use crate::hv_cli::raw_method;
use crate::util::{memo_kind, py_bool};

/// A NodeTuple of the given items.
pub fn nodetuple_new<'py>(py: Python<'py>, items: Vec<Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    let n = items.len();
    // SAFETY: a new GC tuple of the NodeTuple type, filled with new
    // references before it is tracked.
    unsafe {
        let op = crate::ffi::_PyObject_GC_NewVar((*crate::util::state()).NodeTuple_Type, n as isize).cast::<PyTupleObject>();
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

unsafe fn items<'a>(t: *mut PyObject) -> &'a [*mut PyObject] {
    unsafe {
        let t = t.cast::<PyTupleObject>();
        std::slice::from_raw_parts((*t).ob_item.as_ptr(), py::Py_SIZE(t.cast()) as usize)
    }
}

struct CliAnd {
    classifiers: Py<PyTuple>,
    clis: Vec<Py<ObjectClassifier>>,
    memo: Py<PyDict>,
}

impl Classify for CliAnd {
    fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = obj.py();
        let kinds = self.clis.iter().map(|c| c.get().classify(obj)).collect::<PyResult<Vec<_>>>()?;
        memo_kind(self.memo.bind(py), &nodetuple_new(py, kinds)?)
    }
    fn has_memoized_kind(&self) -> bool {
        true
    }
    fn memoized_kind<'py>(&self, kind: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = kind.py();
        let kind = kind
            .cast::<PyTuple>()
            .map_err(|_| PyTypeError::new_err("cli_and_memoized_kind: argument must be a (subtype of) tuple."))?;
        if kind.len() != self.clis.len() {
            return Err(PyValueError::new_err("cli_and_memoized_kind: wrong length of argument."));
        }
        let kinds = self.clis.iter().zip(kind.iter()).map(|(c, k)| c.get().memoized_kind(&k)).collect::<PyResult<Vec<_>>>()?;
        memo_kind(self.memo.bind(py), &nodetuple_new(py, kinds)?)
    }
    fn data<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        Ok(PyTuple::new(py, [self.classifiers.bind(py).as_any(), self.memo.bind(py).as_any()])?.into_any())
    }
    fn traverse(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.classifiers)?;
        visit.call(&self.memo)
    }
}

/// `HV.cli_and(classifiers, memo)`: kind is the tuple of the kinds given by
/// each classifier.
pub unsafe extern "C" fn hv_cli_and(hv: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    unsafe {
        raw_method(hv, args, |hv, args| {
            let (classifiers, memo): (Bound<'_, PyTuple>, Bound<'_, PyDict>) = args.extract()?;
            let clis = classifiers
                .iter()
                .map(|c| expect_classifier(&c, "cli_and: classifiers argument must contain classifier objects.").map(Bound::unbind))
                .collect::<PyResult<Vec<_>>>()?;
            ObjectClassifier::new(hv.py(), CliAnd { classifiers: classifiers.unbind(), clis, memo: memo.unbind() })
        })
    }
}

/// tp_hash of NodeTuple: combines the item addresses.
pub unsafe extern "C" fn nodetuple_hash(v: *mut PyTupleObject) -> Py_hash_t {
    let items = items(v.cast());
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

/// tp_richcompare of NodeTuple: lexicographic on item addresses, then length.
pub unsafe extern "C" fn nodetuple_richcompare(v: *mut PyObject, w: *mut PyObject, op: c_int) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let ms: *mut HeapycState = crate::util::type_state(py::Py_TYPE(v));
        if py::PyObject_TypeCheck(v, (*ms).NodeTuple_Type) == 0 || py::PyObject_TypeCheck(w, (*ms).NodeTuple_Type) == 0 {
            return py::Py_NewRef(py::Py_NotImplemented());
        }
        let (vt, wt) = (items(v), items(w));
        if vt.len() != wt.len() {
            // The common case, for dict lookup which is the intended use.
            if op == py::Py_EQ {
                return py_bool(false);
            } else if op == py::Py_NE {
                return py_bool(true);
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
        py_bool(cmp)
    })
}

/// tp_traverse of NodeTuple: its type, then the tuple items.
pub unsafe extern "C" fn nodetuple_traverse(o: *mut PyObject, visit: Option<unsafe extern "C" fn(*mut PyObject, *mut std::ffi::c_void) -> c_int>, arg: *mut std::ffi::c_void) -> c_int {
    visit!(visit, arg, py::Py_TYPE(o));
    let trav = py::PyTuple_Type.tp_traverse.expect("tuple without tp_traverse");
    trav(o, crate::util::visitproc_of(visit), arg)
}
