//! User-defined classifier (src/heapy/hv_cli_user.c).

use pyo3::ffi::PyObject;
use pyo3::prelude::*;
use pyo3::types::PyTuple;
use pyo3::{PyTraverseError, PyVisit};

use crate::classifier::{Classify, ObjectClassifier};
use crate::ffi::NyHeapViewObject;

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
pub unsafe extern "C" fn hv_cli_user_defined(hv: *mut NyHeapViewObject, args: *mut PyObject, kwds: *mut PyObject) -> *mut PyObject {
    crate::guard::ffi_guard(|| unsafe {
        let _ = hv;
        let py = Python::assume_attached();
        let mut a: [*mut PyObject; 4] = [std::ptr::null_mut(); 4];
        let kwlist = [c"cond_cli".as_ptr(), c"cond_kind".as_ptr(), c"classify".as_ptr(), c"memoized_kind".as_ptr(), std::ptr::null()];
        if pyo3::ffi::PyArg_ParseTupleAndKeywords(
            args,
            kwds,
            c"O!OOO:user_defined".as_ptr(),
            kwlist.as_ptr(),
            py.get_type::<ObjectClassifier>().as_type_ptr(),
            &mut a[0] as *mut _,
            &mut a[1] as *mut _,
            &mut a[2] as *mut _,
            &mut a[3] as *mut _,
        ) == 0
        {
            return std::ptr::null_mut();
        }
        let [cond_cli, cond_kind, classify, memoized_kind] = a.map(|p| Borrowed::from_ptr(py, p).to_owned().unbind());
        let imp = CliUser { cond_cli: cond_cli.cast_bound::<ObjectClassifier>(py).expect("checked by O!").clone().unbind(), cond_kind, classify, memoized_kind };
        crate::util::into_raw(py, ObjectClassifier::new(py, imp))
    })
}
