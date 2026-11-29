//! First-matching-index classifier (src/heapy/hv_cli_findex.c).

use pyo3::exceptions::PyTypeError;
use pyo3::ffi::PyObject;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyString, PyTuple};
use pyo3::{PyTraverseError, PyVisit};

use crate::classifier::{Classify, Cmp, ObjectClassifier};
use crate::ffi::NyHeapViewObject;
use crate::hv_cli::{raw_method, rich_le};
use crate::util::memo_kind;

struct Alt {
    cli: Py<ObjectClassifier>,
    kind: Py<PyAny>, // memoized
    cmp: Cmp,
}

struct CliFindex {
    alts: Py<PyTuple>, // of (classifier, kind, cmp-string)
    memo: Py<PyDict>,
    parsed: Vec<Alt>,
}

impl Classify for CliFindex {
    /// The index of the first alternative whose classifier matches obj (or
    /// the number of alternatives if none does).
    fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = obj.py();
        let mut index = self.parsed.len();
        for (i, alt) in self.parsed.iter().enumerate() {
            let cli = alt.cli.get();
            if cli.compare(&cli.classify(obj)?, alt.kind.bind(py), alt.cmp)? {
                index = i;
                break;
            }
        }
        self.memoized_kind(index.into_pyobject(py)?.as_any())
    }
    fn has_memoized_kind(&self) -> bool {
        true
    }
    fn memoized_kind<'py>(&self, kind: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        memo_kind(self.memo.bind(kind.py()), kind)
    }
    fn has_le(&self) -> bool {
        true
    }
    fn le(&self, a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> PyResult<bool> {
        rich_le(a, b)
    }
    fn data<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let kinds = PyTuple::new(py, self.parsed.iter().map(|a| a.kind.bind(py)))?;
        let cmps = PyTuple::new(py, self.parsed.iter().map(|a| a.cmp as i32))?;
        Ok(PyTuple::new(py, [self.alts.bind(py).as_any(), self.memo.bind(py).as_any(), kinds.as_any(), cmps.as_any()])?.into_any())
    }
    fn traverse(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.alts)?;
        visit.call(&self.memo)?;
        for a in &self.parsed {
            visit.call(&a.cli)?;
            visit.call(&a.kind)?;
        }
        Ok(())
    }
}

/// `HV.cli_findex(alts, memo)` with alts a tuple of (classifier, kind, cmp).
pub unsafe extern "C" fn hv_cli_findex(hv: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    unsafe {
        raw_method(hv, args, |hv, args| {
            let (alts, memo): (Bound<'_, PyTuple>, Bound<'_, PyDict>) = args.extract()?;
            let mut checked = Vec::with_capacity(alts.len());
            for ckc in alts.iter() {
                let ckc = ckc.cast_into::<PyTuple>().map_err(|_| PyTypeError::new_err("Tuple of TUPLES expected."))?;
                if ckc.len() != 3 {
                    return Err(PyTypeError::new_err("Tuple of TRIPLES expected."));
                }
                let cli = ckc
                    .get_item(0)?
                    .cast_into::<ObjectClassifier>()
                    .map_err(|_| PyTypeError::new_err("Tuple of triples with [0] a CLASSIFIER expected."))?;
                let cmp = ckc.get_item(2)?;
                if !cmp.is_instance_of::<PyString>() {
                    return Err(PyTypeError::new_err("Tuple of triples with [2] a STRING expected."));
                }
                checked.push((cli, ckc.get_item(1)?, Cmp::parse(&cmp)?));
            }
            let parsed = checked
                .into_iter()
                .map(|(cli, kind, cmp)| Ok(Alt { kind: cli.get().memoized_kind(&kind)?.unbind(), cli: cli.unbind(), cmp }))
                .collect::<PyResult<Vec<_>>>()?;
            ObjectClassifier::new(hv.py(), CliFindex { alts: alts.unbind(), memo: memo.unbind(), parsed })
        })
    }
}
