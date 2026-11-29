//! The AND classifier (src/heapy/hv_cli_and.c).

use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};
use pyo3::{PyTraverseError, PyVisit};

use crate::classifier::{expect_classifier, Classify, ObjectClassifier};
use crate::heapview::HeapView;
use crate::nodetuple::nodetuple_new;
use crate::util::memo_kind;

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
        let kind =
            kind.cast::<PyTuple>().map_err(|_| PyTypeError::new_err("cli_and_memoized_kind: argument must be a (subtype of) tuple."))?;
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
pub fn new<'py>(
    hv: &Bound<'py, HeapView>,
    classifiers: &Bound<'py, PyTuple>,
    memo: &Bound<'py, PyDict>,
) -> PyResult<Bound<'py, ObjectClassifier>> {
    let clis = classifiers
        .iter()
        .map(|c| expect_classifier(&c, "cli_and: classifiers argument must contain classifier objects.").map(Bound::unbind))
        .collect::<PyResult<Vec<_>>>()?;
    ObjectClassifier::new(hv.py(), CliAnd { classifiers: classifiers.clone().unbind(), clis, memo: memo.clone().unbind() })
}
