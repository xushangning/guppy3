//! User-defined classifier (src/heapy/hv_cli_user.c).

use pyo3::prelude::*;
use pyo3::types::PyTuple;
use pyo3::{PyTraverseError, PyVisit};

use crate::classifier::{Classify, ObjectClassifier};

struct CliUser {
    cond_cli: Py<ObjectClassifier>,
    cond_kind: Py<PyAny>,
    classify: Py<PyAny>,
    memoized_kind: Py<PyAny>,
}

impl Classify for CliUser {
    /// None unless `cond_cli` classifies obj as `cond_kind`; then the result
    /// of calling `classify(obj)`.
    fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = obj.py();
        if self.cond_cli.get().classify(obj)?.is(&self.cond_kind) {
            self.classify.bind(py).call1((obj,))
        } else {
            Ok(py.None().into_bound(py))
        }
    }
    fn has_memoized_kind(&self) -> bool {
        true
    }
    fn memoized_kind<'py>(&self, kind: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let mk = self.memoized_kind.bind(kind.py());
        if !mk.is_none() && !kind.is_none() {
            mk.call1((kind,))
        } else {
            Ok(kind.clone())
        }
    }
    fn data<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let items = [self.cond_cli.bind(py).as_any(), self.cond_kind.bind(py), self.classify.bind(py), self.memoized_kind.bind(py)];
        Ok(PyTuple::new(py, items)?.into_any())
    }
    fn traverse(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.cond_cli)?;
        visit.call(&self.cond_kind)?;
        visit.call(&self.classify)?;
        visit.call(&self.memoized_kind)
    }
}

/// `HV.cli_user_defined(cond_cli, cond_kind, classify, memoized_kind)`
pub fn new<'py>(
    py: Python<'py>,
    cond_cli: &Bound<'py, ObjectClassifier>,
    cond_kind: &Bound<'py, PyAny>,
    classify: &Bound<'py, PyAny>,
    memoized_kind: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, ObjectClassifier>> {
    let imp = CliUser {
        cond_cli: cond_cli.clone().unbind(),
        cond_kind: cond_kind.clone().unbind(),
        classify: classify.clone().unbind(),
        memoized_kind: memoized_kind.clone().unbind(),
    };
    ObjectClassifier::new(py, imp)
}
