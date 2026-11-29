//! Producer (allocation traceback) classifier (src/heapy/hv_cli_prod.c).

use std::mem::size_of;
use std::sync::atomic::{AtomicIsize, Ordering};

use pyo3::exceptions::{PyException, PyMemoryError, PyUserWarning};
use pyo3::ffi as py;
use pyo3::ffi::PyObject;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PySequence, PyTuple};
use pyo3::{PyTraverseError, PyVisit};

use crate::classifier::{Classify, ObjectClassifier};
use crate::ffi::{NyHeapViewObject, PyGC_Head, _PyTraceMalloc_GetTraceback, _PyType_PreHeaderSize, PY_VERSION_HEX};
use crate::hv_cli::raw_method;
use crate::util::memo_kind;

/// sizeof(PyGC_Head) of the running interpreter; 0 until initialized. It
/// can differ from the compile-time value across minor releases
/// (python/cpython@8766cb7).
static SIZEOF_PYGC_HEAD: AtomicIsize = AtomicIsize::new(0);

const INTERNAL_MODULE: &str = "_testinternalcapi";

fn lazy_init(py: Python<'_>) -> PyResult<()> {
    if SIZEOF_PYGC_HEAD.load(Ordering::Relaxed) != 0 {
        return Ok(());
    }
    let compiled = size_of::<PyGC_Head>() as isize;
    // SAFETY: reading CPython's version constant.
    if unsafe { py::Py_Version } == PY_VERSION_HEX as std::ffi::c_ulong {
        SIZEOF_PYGC_HEAD.store(compiled, Ordering::Relaxed);
        return Ok(());
    }
    let size = py.import(INTERNAL_MODULE).and_then(|m| m.getattr("SIZEOF_PYGC_HEAD")).and_then(|a| a.extract::<isize>());
    match size {
        Ok(n) if n >= 0 => {
            SIZEOF_PYGC_HEAD.store(n, Ordering::Relaxed);
            Ok(())
        }
        Ok(_) => Ok(()),
        // Fall back to the compile-time size for ordinary exceptions.
        Err(e) if e.is_instance_of::<PyException>(py) && !e.is_instance_of::<PyMemoryError>(py) => {
            SIZEOF_PYGC_HEAD.store(compiled, Ordering::Relaxed);
            let msg = format!("Unable to determine sizeof(PyGC_Head) from {INTERNAL_MODULE}.SIZEOF_PYGC_HEAD, assuming {compiled}");
            PyErr::warn(py, &py.get_type::<PyUserWarning>(), &std::ffi::CString::new(msg).expect("no NUL"), 1)
        }
        Err(e) => Err(e),
    }
}

struct CliProd {
    hv: Py<PyAny>,
    memo: Py<PyDict>,
}

impl Classify for CliProd {
    /// The first frame of the tracemalloc traceback of obj's allocation, or None.
    fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = obj.py();
        // Address of the allocation; see _tracemalloc.c:_tracemalloc__get_object_traceback.
        // SAFETY: type pointer of a live object; the helpers only read it.
        let tb = unsafe {
            let type_ = py::Py_TYPE(obj.as_ptr());
            let is_gc = py::PyType_IS_GC(type_) != 0;
            let mut ptr = obj.as_ptr() as usize;
            if is_gc {
                ptr -= SIZEOF_PYGC_HEAD.load(Ordering::Relaxed) as usize;
            }
            // https://github.com/python/cpython/issues/101430. _PyType_PreHeaderSize
            // includes the compile-time sizeof(PyGC_Head), already accounted for.
            ptr -= _PyType_PreHeaderSize(type_.cast());
            if is_gc {
                ptr += size_of::<PyGC_Head>();
            }
            Bound::from_owned_ptr_or_err(py, _PyTraceMalloc_GetTraceback(0, ptr))?
        };
        let kind = match tb.cast::<PySequence>() {
            Ok(seq) if seq.len()? > 0 => seq.get_item(0)?,
            _ => py.None().into_bound(py),
        };
        self.memoized_kind(&kind)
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
    /// a <= b for (filename, lineno) kinds: filename starts with b's and
    /// lineno <= b's; None elements match anything.
    fn le(&self, a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> PyResult<bool> {
        if a.is_none() || b.is_none() {
            return Ok(a.is_none() && b.is_none());
        }
        let (Ok(a), Ok(b)) = (a.cast::<PyTuple>(), b.cast::<PyTuple>()) else { return Ok(false) };
        for i in 0..2 {
            let (ae, be) = (a.get_item(i)?, b.get_item(i)?);
            if ae.is_none() || be.is_none() || ae.eq(&be)? {
                continue;
            }
            let ok = if i == 0 {
                // filename: a.startswith(b)
                let (Ok(aseq), Ok(bseq)) = (ae.cast::<PySequence>(), be.cast::<PySequence>()) else { return Ok(false) };
                aseq.get_slice(0, bseq.len()?)?.eq(&be)?
            } else {
                ae.le(&be)? // lineno
            };
            if !ok {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn data<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        Ok(PyTuple::new(py, [self.hv.bind(py).as_any(), self.memo.bind(py).as_any()])?.into_any())
    }
    fn traverse(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.hv)?;
        visit.call(&self.memo)
    }
}

/// `HV.cli_prod(memo)`: classifies by the allocating source line.
pub unsafe extern "C" fn hv_cli_prod(hv: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    unsafe {
        raw_method(hv, args, |hv, args| {
            let (memo,): (Bound<'_, PyDict>,) = args.extract()?;
            lazy_init(hv.py())?;
            ObjectClassifier::new(hv.py(), CliProd { hv: hv.clone().unbind(), memo: memo.unbind() })
        })
    }
}
