//! Referrer-classification-set classifier (src/heapy/hv_cli_rcs.c).

use std::ops::ControlFlow;

use pyo3::exceptions::PyTypeError;
use pyo3::ffi::PyObject;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};
use pyo3::{PyTraverseError, PyVisit};

use crate::classifier::{Classify, ObjectClassifier};
use crate::ffi::NyHeapViewObject;
use crate::hv_cli::{hv_nodeset, raw_method, rich_le};
use crate::iterate::{for_each_item, materialize};
use crate::nodegraph::NodeGraph;
use crate::sets::{is_nodeset, NodeSet};
use crate::util::memo_kind;

struct CliRcs {
    hv: Py<PyAny>,
    cli: Py<ObjectClassifier>,
    rg: Py<NodeGraph>,
    memo: Py<PyDict>,
}

impl CliRcs {
    fn freeze_and_memoize<'py>(&self, ns: NodeSet<'py>) -> PyResult<Bound<'py, PyAny>> {
        let py = ns.as_any().py();
        memo_kind(self.memo.bind(py), ns.freeze()?.as_any())
    }
}

impl Classify for CliRcs {
    /// The set of classifications of obj's referrers (from the referrer graph).
    fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = obj.py();
        let ri = hv_nodeset(py, &self.hv)?;
        let referrers = hv_nodeset(py, &self.hv)?;
        for r in self.rg.get().targets(py, obj) {
            if !r.is_none() {
                referrers.insert(&r)?;
            }
        }
        let cli = self.cli.get();
        referrers.for_each(|r| {
            ri.insert(&cli.classify(&r)?)?;
            Ok(ControlFlow::Continue(()))
        })?;
        self.freeze_and_memoize(ri)
    }
    fn has_memoized_kind(&self) -> bool {
        true
    }
    fn memoized_kind<'py>(&self, kind: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = kind.py();
        if !is_nodeset(kind) {
            return Err(PyTypeError::new_err("hv_cli_rcs_memoized_kind: nodeset object (immutable) expected."));
        }
        let cli = self.cli.get();
        if !cli.has_memoized_kind(py) {
            return memo_kind(self.memo.bind(py), kind);
        }
        let mat = materialize(kind)?;
        let ns = hv_nodeset(py, &self.hv)?;
        for_each_item(&mat, |k| {
            ns.insert(&cli.memoized_kind(&k)?)?;
            Ok(ControlFlow::Continue(()))
        })?;
        self.freeze_and_memoize(ns)
    }
    fn has_le(&self) -> bool {
        true
    }
    fn le(&self, a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> PyResult<bool> {
        rich_le(a, b)
    }
    fn data<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let items = [self.hv.bind(py).as_any(), self.cli.bind(py).as_any(), self.rg.bind(py).as_any(), self.memo.bind(py).as_any()];
        Ok(PyTuple::new(py, items)?.into_any())
    }
    fn traverse(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.hv)?;
        visit.call(&self.cli)?;
        visit.call(&self.rg)?;
        visit.call(&self.memo)
    }
}

/// `HV.cli_rcs(referrers, classifier, memo)`
pub unsafe extern "C" fn hv_cli_rcs(hv: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    unsafe {
        raw_method(hv, args, |hv, args| {
            let (rg, cli, memo): (Bound<'_, NodeGraph>, Bound<'_, ObjectClassifier>, Bound<'_, PyDict>) = args.extract()?;
            ObjectClassifier::new(hv.py(), CliRcs { hv: hv.clone().unbind(), cli: cli.unbind(), rg: rg.unbind(), memo: memo.unbind() })
        })
    }
}
