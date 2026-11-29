//! Simple classifiers (src/heapy/hv_cli.c, hv_cli_id.c, hv_cli_indisize.c)
//! and what every `HV.cli_*` constructor shares.

use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple, PyType};
use pyo3::{PyTraverseError, PyVisit};

use crate::classifier::{Classify, ObjectClassifier};
use crate::heapview::HeapView;
use crate::sets::NodeSet;
use crate::util::memo_kind;

// ---- what classifiers need from the HeapView -----------------------------------

/// A new mutable node set hidden from the HeapView (hv_mutnodeset_new).
pub fn hv_nodeset<'py>(py: Python<'py>, hv: &Py<HeapView>) -> PyResult<NodeSet<'py>> {
    hv.get().new_nodeset(py)
}

/// `a <= b` by Python comparison, the order of most classifiers' kinds.
pub fn rich_le(a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> PyResult<bool> {
    a.le(b)
}

/// A classifier whose only data is the HeapView.
macro_rules! hv_only_traverse {
    () => {
        fn data<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
            Ok(self.hv.bind(py).clone().into_any())
        }
        fn traverse(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
            visit.call(&self.hv)
        }
    };
}

// ---- cli_none -----------------------------------------------------------------

struct CliNone {
    hv: Py<HeapView>,
}

impl Classify for CliNone {
    fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        Ok(obj.py().None().into_bound(obj.py()))
    }
    fn has_le(&self) -> bool {
        true
    }
    fn le(&self, _a: &Bound<'_, PyAny>, _b: &Bound<'_, PyAny>) -> PyResult<bool> {
        Ok(true)
    }
    hv_only_traverse!();
}

pub fn new_none<'py>(hv: &Bound<'py, HeapView>) -> PyResult<Bound<'py, ObjectClassifier>> {
    ObjectClassifier::new(hv.py(), CliNone { hv: hv.clone().unbind() })
}

// ---- cli_type -----------------------------------------------------------------

struct CliType {
    hv: Py<HeapView>,
}

impl Classify for CliType {
    fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        Ok(obj.get_type().into_any())
    }
    fn has_le(&self) -> bool {
        true
    }
    fn le(&self, a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> PyResult<bool> {
        match (a.cast::<PyType>(), b.cast::<PyType>()) {
            (Ok(a), Ok(b)) => Ok(a.is(b) || a.is_subclass(b)?),
            _ => Err(pyo3::exceptions::PyTypeError::new_err("hv_cli_type_le: types expected")),
        }
    }
    hv_only_traverse!();
}

pub fn new_type<'py>(hv: &Bound<'py, HeapView>) -> PyResult<Bound<'py, ObjectClassifier>> {
    ObjectClassifier::new(hv.py(), CliType { hv: hv.clone().unbind() })
}

// ---- cli_id -------------------------------------------------------------------

struct CliId {
    hv: Py<HeapView>,
}

impl Classify for CliId {
    fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        Ok(obj.clone())
    }
    fn has_le(&self) -> bool {
        true
    }
    fn le(&self, a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> PyResult<bool> {
        Ok(a.as_ptr() <= b.as_ptr())
    }
    hv_only_traverse!();
}

pub fn new_id<'py>(hv: &Bound<'py, HeapView>) -> PyResult<Bound<'py, ObjectClassifier>> {
    ObjectClassifier::new(hv.py(), CliId { hv: hv.clone().unbind() })
}

// ---- cli_idset ----------------------------------------------------------------

struct CliIdset {
    hv: Py<HeapView>,
}

impl Classify for CliIdset {
    fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let tag = self.hv.get().hiding_tag(obj.py());
        Ok(NodeSet::singleton(obj, tag.as_ref())?.into_any())
    }
    fn has_le(&self) -> bool {
        true
    }
    fn le(&self, a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> PyResult<bool> {
        rich_le(a, b)
    }
    hv_only_traverse!();
}

pub fn new_idset<'py>(hv: &Bound<'py, HeapView>) -> PyResult<Bound<'py, ObjectClassifier>> {
    ObjectClassifier::new(hv.py(), CliIdset { hv: hv.clone().unbind() })
}

// ---- cli_indisize -------------------------------------------------------------

struct CliIndisize {
    hv: Py<HeapView>,
    memo: Py<PyDict>,
}

impl Classify for CliIndisize {
    fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let size = HeapView::size(self.hv.bind(obj.py()), obj)?.into_pyobject(obj.py())?;
        self.memoized_kind(size.as_any())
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
        Ok(PyTuple::new(py, [self.hv.bind(py).as_any(), self.memo.bind(py).as_any()])?.into_any())
    }
    fn traverse(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.hv)?;
        visit.call(&self.memo)
    }
}

pub fn new_indisize<'py>(hv: &Bound<'py, HeapView>, memo: &Bound<'py, PyDict>) -> PyResult<Bound<'py, ObjectClassifier>> {
    ObjectClassifier::new(hv.py(), CliIndisize { hv: hv.clone().unbind(), memo: memo.clone().unbind() })
}
