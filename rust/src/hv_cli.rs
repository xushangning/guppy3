//! Simple classifiers (src/heapy/hv_cli.c, hv_cli_id.c, hv_cli_indisize.c)
//! and what every `HV.cli_*` constructor shares.

use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple, PyType};
use pyo3::{PyTraverseError, PyVisit};

use crate::classifier::{Classify, ObjectClassifier};
use crate::ffi::NyHeapViewObject;
use crate::sets::NodeSet;
use crate::util::memo_kind;

// ---- access to the (not yet converted) HeapView -------------------------------

/// The C struct of a HeapView.
pub fn hv_struct(hv: &Py<PyAny>) -> *mut NyHeapViewObject {
    hv.as_ptr().cast()
}

/// The HeapView's hiding tag, if set.
pub fn hv_hiding_tag<'py>(py: Python<'py>, hv: &Py<PyAny>) -> Option<Bound<'py, PyAny>> {
    // SAFETY: a live HeapView; the tag is a borrowed reference or NULL.
    let tag = unsafe { (*hv_struct(hv))._hiding_tag_ };
    // SAFETY: as above.
    unsafe { Borrowed::from_ptr_or_opt(py, tag) }.map(|t| t.to_owned())
}

/// A new mutable node set hidden from the HeapView (hv_mutnodeset_new).
pub fn hv_nodeset<'py>(py: Python<'py>, hv: &Py<PyAny>) -> PyResult<NodeSet<'py>> {
    NodeSet::new_hiding(py, hv_hiding_tag(py, hv).as_ref())
}

/// The individual size of `obj` as the HeapView sees it.
pub fn hv_size(hv: &Py<PyAny>, obj: &Bound<'_, PyAny>) -> PyResult<usize> {
    // SAFETY: a live HeapView and object.
    let size = unsafe { crate::xt::hv_std_size(hv_struct(hv), obj.as_ptr()) };
    if size == usize::MAX {
        Err(PyErr::fetch(obj.py()))
    } else {
        Ok(size)
    }
}

/// Body of a raw `HV.cli_*` method: run `f` on the HeapView and the
/// argument tuple, under the panic guard.
///
/// # Safety
/// `hv` must be a live HeapView and `args` a tuple (METH_VARARGS).
pub unsafe fn raw_method(
    hv: *mut NyHeapViewObject,
    args: *mut pyo3::ffi::PyObject,
    f: impl for<'py> FnOnce(&Bound<'py, PyAny>, &Bound<'py, PyTuple>) -> PyResult<Bound<'py, ObjectClassifier>>,
) -> *mut pyo3::ffi::PyObject {
    crate::guard::ffi_guard(|| unsafe {
        let py = Python::assume_attached();
        let hv = Borrowed::from_ptr(py, hv.cast()).to_owned();
        let args = if args.is_null() { PyTuple::empty(py) } else { Borrowed::from_ptr(py, args).cast_unchecked::<PyTuple>().to_owned() };
        crate::util::into_raw(py, f(&hv, &args))
    })
}

/// `a <= b` by Python comparison, the order of most classifiers' kinds.
pub fn rich_le(a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> PyResult<bool> {
    a.le(b)
}

/// A classifier whose only data is the HeapView.
macro_rules! hv_only_traverse {
    () => {
        fn data<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
            Ok(self.hv.bind(py).clone())
        }
        fn traverse(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
            visit.call(&self.hv)
        }
    };
}

// ---- cli_none -----------------------------------------------------------------

struct CliNone {
    hv: Py<PyAny>,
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

/// `HV.cli_none()`: classifies every object as None.
pub unsafe extern "C" fn hv_cli_none(hv: *mut NyHeapViewObject, args: *mut pyo3::ffi::PyObject) -> *mut pyo3::ffi::PyObject {
    unsafe { raw_method(hv, args, |hv, _| ObjectClassifier::new(hv.py(), CliNone { hv: hv.clone().unbind() })) }
}

// ---- cli_type -----------------------------------------------------------------

struct CliType {
    hv: Py<PyAny>,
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

/// `HV.cli_type()`: classifies by type.
pub unsafe extern "C" fn hv_cli_type(hv: *mut NyHeapViewObject, args: *mut pyo3::ffi::PyObject) -> *mut pyo3::ffi::PyObject {
    unsafe { raw_method(hv, args, |hv, _| ObjectClassifier::new(hv.py(), CliType { hv: hv.clone().unbind() })) }
}

// ---- cli_id -------------------------------------------------------------------

struct CliId {
    hv: Py<PyAny>,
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

/// `HV.cli_id()`: classifies by identity.
pub unsafe extern "C" fn hv_cli_id(hv: *mut NyHeapViewObject, args: *mut pyo3::ffi::PyObject) -> *mut pyo3::ffi::PyObject {
    unsafe { raw_method(hv, args, |hv, _| ObjectClassifier::new(hv.py(), CliId { hv: hv.clone().unbind() })) }
}

// ---- cli_idset ----------------------------------------------------------------

struct CliIdset {
    hv: Py<PyAny>,
}

impl Classify for CliIdset {
    fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let tag = hv_hiding_tag(obj.py(), &self.hv);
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

/// `HV.cli_idset()`: classifies by a singleton set of the object.
pub unsafe extern "C" fn hv_cli_idset(hv: *mut NyHeapViewObject, args: *mut pyo3::ffi::PyObject) -> *mut pyo3::ffi::PyObject {
    unsafe { raw_method(hv, args, |hv, _| ObjectClassifier::new(hv.py(), CliIdset { hv: hv.clone().unbind() })) }
}

// ---- cli_indisize -------------------------------------------------------------

struct CliIndisize {
    hv: Py<PyAny>,
    memo: Py<PyDict>,
}

impl Classify for CliIndisize {
    fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let size = hv_size(&self.hv, obj)?.into_pyobject(obj.py())?;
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

/// `HV.cli_indisize(memo)`: classifies by individual size.
pub unsafe extern "C" fn hv_cli_indisize(hv: *mut NyHeapViewObject, args: *mut pyo3::ffi::PyObject) -> *mut pyo3::ffi::PyObject {
    unsafe {
        raw_method(hv, args, |hv, args| {
            let (memo,): (Bound<'_, PyDict>,) = args.extract()?;
            ObjectClassifier::new(hv.py(), CliIndisize { hv: hv.clone().unbind(), memo: memo.unbind() })
        })
    }
}
