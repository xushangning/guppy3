//! Relation objects (src/heapy/hv_cli_rel.c): how one object refers to
//! another. The inrel classifier, which makes them, is classifier/inrel.rs.

use std::ffi::c_int;

use pyo3::basic::CompareOp;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyBool;
use pyo3::{PyTraverseError, PyVisit};

use crate::ffi::NYHR_LIMIT;
use crate::gil::GilCell;

// How an object refers to another: a relation kind (NYHR_*) and a relator
// (attribute name, index, key ...). The C type has an empty docstring.
#[pyclass(module = "guppy.heapy.heapyc", name = "Relation", frozen, immutable_type)]
#[allow(clippy::empty_docs)]
// The exact C docstring (empty); `///` would not preserve it.
#[doc = ""]
pub struct Relation {
    // Mutable only for the inrel classifier's reused lookup key.
    pub(crate) kind: GilCell<c_int>,
    pub(crate) relator: GilCell<Py<PyAny>>,
}

impl Relation {
    pub fn new(py: Python<'_>, kind: c_int, relator: Py<PyAny>) -> PyResult<Bound<'_, Relation>> {
        Bound::new(py, Relation { kind: GilCell::new(kind), relator: GilCell::new(relator) })
    }

    pub(crate) fn relator<'py>(&self, py: Python<'py>) -> Bound<'py, PyAny> {
        self.relator.borrow(py).bind(py).clone()
    }
}

#[pymethods]
impl Relation {
    #[new]
    #[pyo3(signature = (kind, relator), text_signature = None)]
    fn py_new(kind: c_int, relator: Py<PyAny>) -> PyResult<Self> {
        if !(0 < kind && kind < NYHR_LIMIT as c_int) {
            return Err(PyValueError::new_err(format!("rel_new: Invalid relation kind: {kind}, must be > 0 and < {NYHR_LIMIT}.")));
        }
        Ok(Relation { kind: GilCell::new(kind), relator: GilCell::new(relator) })
    }

    #[getter(kind)]
    fn get_kind(&self, py: Python<'_>) -> c_int {
        *self.kind.borrow(py)
    }

    #[getter(relator)]
    fn get_relator<'py>(&self, py: Python<'py>) -> Bound<'py, PyAny> {
        self.relator(py)
    }

    /// Hash of the relator mixed with the kind.
    fn __hash__(&self, py: Python<'_>) -> PyResult<isize> {
        let x = self.relator(py).hash()?;
        Ok(match x ^ *self.kind.borrow(py) as isize {
            -1 => -2,
            x => x,
        })
    }

    /// By kind, then by relator.
    fn __richcmp__<'py>(&self, other: &Bound<'py, PyAny>, op: CompareOp) -> PyResult<Bound<'py, PyAny>> {
        let py = other.py();
        let Ok(other) = other.cast::<Relation>() else {
            return Ok(py.NotImplemented().into_bound(py));
        };
        let (a, b) = (*self.kind.borrow(py), *other.get().kind.borrow(py));
        if a != b {
            return Ok(PyBool::new(py, op.matches(a.cmp(&b))).to_owned().into_any());
        }
        self.relator(py).rich_compare(other.get().relator(py), op)
    }

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        // SAFETY: tp_traverse runs with the GIL held.
        let py = unsafe { Python::assume_attached() };
        let ptr = self.relator.try_borrow(py).map(|r| r.as_ptr());
        crate::gil::visit_ptrs(&visit, ptr)
    }
}
