//! Relation objects and the inrel classifier (src/heapy/hv_cli_rel.c).

use std::ffi::c_int;
use std::ops::ControlFlow;

use pyo3::basic::CompareOp;
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::ffi as py;
use pyo3::ffi::PyObject;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyInt, PyString, PyTuple};
use pyo3::{PyTraverseError, PyVisit};

use crate::classifier::{Classify, ObjectClassifier};
use crate::ffi::{NyHeapRelate, NyHeapViewObject, NYHR_LIMIT};
use crate::gil::GilCell;
use crate::hv_cli::{hv_nodeset, hv_struct, raw_method, rich_le};
use crate::iterate::{for_each_item, materialize};
use crate::nodegraph::NodeGraph;
use crate::sets::NodeSet;
use crate::stw::StopWorld;

// How an object refers to another: a relation kind (NYHR_*) and a relator
// (attribute name, index, key ...). The C type has an empty docstring.
#[pyclass(module = "guppy.heapy.heapyc", name = "Relation", frozen, immutable_type)]
#[doc = ""]
pub struct Relation {
    // Mutable only for the inrel classifier's reused lookup key.
    kind: GilCell<c_int>,
    relator: GilCell<Py<PyAny>>,
}

impl Relation {
    pub fn new(py: Python<'_>, kind: c_int, relator: Py<PyAny>) -> PyResult<Bound<'_, Relation>> {
        Bound::new(py, Relation { kind: GilCell::new(kind), relator: GilCell::new(relator) })
    }

    fn relator<'py>(&self, py: Python<'py>) -> Bound<'py, PyAny> {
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
        match self.relator.try_borrow(py) {
            Some(r) => visit.call(&*r),
            None => Ok(()),
        }
    }
}

// ---- the inrel classifier ----------------------------------------------------

/// Relations with these relator types are memoized even while the world is
/// stopped (their hash and equality run no Python code).
fn should_memoize_in_stw(relator: &Bound<'_, PyAny>) -> bool {
    relator.is_none() || relator.is_exact_instance_of::<PyBool>() || relator.is_exact_instance_of::<PyInt>() || relator.is_exact_instance_of::<PyString>()
}

struct CliInrel {
    hv: Py<PyAny>,
    rg: Py<NodeGraph>,
    /// A relation reused as a lookup key in memorel_stw.
    rel: Py<Relation>,
    memokind: Py<PyDict>,
    memorel: Py<PyDict>,
    memorel_stw: Py<PyDict>,
}

impl CliInrel {
    /// Memoize a kind whose relations are already memoized.
    fn fast_memoized_kind<'py>(&self, kind: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        crate::util::dict_setdefault(self.memokind.bind(kind.py()), kind, kind)
    }

    /// The memoized relation (kind, relator), found by the reused key.
    fn memoized_relation<'py>(&self, py: Python<'py>, kind: c_int, relator: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let key = self.rel.get();
        *key.kind.borrow_mut(py) = kind;
        let old = key.relator.replace(py, relator.clone().unbind());
        let found = self.memorel_stw.bind(py).get_item(self.rel.bind(py));
        drop(key.relator.replace(py, old));
        if let Some(rel) = found? {
            return Ok(rel);
        }
        let rel = Relation::new(py, kind, relator.unbind())?.into_any();
        self.memorel_stw.bind(py).set_item(&rel, &rel)?;
        Ok(rel)
    }
}

#[repr(C)]
struct InrelVisit<'a, 'py> {
    hr: NyHeapRelate, // must be first: the visit callback gets &hr
    cli: &'a CliInrel,
    py: Python<'py>,
    relset: NodeSet<'py>,
    has_unsafe: bool,
    error: Option<PyErr>,
}

unsafe extern "C" fn inrel_visit(kind: u32, relator: *mut PyObject, arg: *mut NyHeapRelate) -> c_int {
    crate::guard::ffi_guard(|| unsafe {
        // SAFETY: arg is the hr field at the start of an InrelVisit.
        let v = &mut *arg.cast::<InrelVisit<'_, '_>>();
        let py = v.py;
        let r = (|| {
            // relator is a new reference from the relate function, or NULL.
            let relator = match Bound::from_owned_ptr_or_opt(py, relator) {
                Some(r) => r,
                None => match PyErr::take(py) {
                    Some(e) => return Err(e),
                    None => py.None().into_bound(py),
                },
            };
            let rel = if should_memoize_in_stw(&relator) {
                v.cli.memoized_relation(py, kind as c_int, relator)?
            } else {
                v.has_unsafe = true;
                Relation::new(py, kind as c_int, relator.unbind())?.into_any()
            };
            v.relset.insert(&rel)?;
            Ok(())
        })();
        match r {
            Ok(()) => 0,
            Err(e) => {
                v.error = Some(e);
                -1
            }
        }
    })
}

impl Classify for CliInrel {
    /// The set of relations by which obj's referrers refer to it.
    fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = obj.py();
        let referrers = self.rg.get().targets(py, obj);
        // Not a stop-the-world node set: it must hold the temporary relation
        // objects of non-memoized relators.
        let relset = hv_nodeset(py, &self.hv)?;
        let mut v = InrelVisit {
            hr: NyHeapRelate { flags: 0, hv: self.hv.as_ptr(), src: std::ptr::null_mut(), tgt: obj.as_ptr(), visit: Some(inrel_visit) },
            cli: self,
            py,
            relset,
            has_unsafe: false,
            error: None,
        };
        {
            // SAFETY: the relate functions only report relations; Python code
            // runs only for hashing relators of other types (memorel).
            let _world = unsafe { StopWorld::new() };
            for src in referrers.iter().filter(|r| !r.is_none()) {
                v.hr.src = src.as_ptr();
                // SAFETY: hv is a live HeapView; its ExtraType for the
                // referrer's type relates the referrer to obj through v.hr.
                let r = unsafe {
                    let xt = crate::xt::hv_extra_type(hv_struct(&self.hv), py::Py_TYPE(src.as_ptr()));
                    if xt == &raw mut crate::data::xt_error {
                        return Err(PyErr::fetch(py));
                    }
                    ((*xt).xt_relate.expect("ExtraType without xt_relate"))(xt, &mut v.hr)
                };
                if let Some(e) = v.error.take() {
                    return Err(e);
                }
                if r == -1 {
                    return Err(PyErr::fetch(py));
                }
            }
        }
        let relset = v.relset.freeze()?;
        if v.has_unsafe {
            self.memoized_kind(relset.as_any())
        } else {
            self.fast_memoized_kind(relset.as_any())
        }
    }
    fn has_memoized_kind(&self) -> bool {
        true
    }
    fn memoized_kind<'py>(&self, kind: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = kind.py();
        let mat = materialize(kind)?;
        let ns = hv_nodeset(py, &self.hv)?;
        for_each_item(&mat, |rel| {
            let r = rel.cast::<Relation>().map_err(|_| {
                let name = rel.get_type().name().map(|n| n.to_string()).unwrap_or_default();
                PyTypeError::new_err(format!("inrel_visit_memoize_relation: can only memoize relation (not \"{name:.200}\")"))
            })?;
            let memorel = if should_memoize_in_stw(&r.get().relator(py)) { &self.memorel_stw } else { &self.memorel };
            ns.insert(&crate::util::dict_setdefault(memorel.bind(py), &rel, &rel)?)?;
            Ok(ControlFlow::Continue(()))
        })?;
        self.fast_memoized_kind(ns.freeze()?.as_any())
    }
    fn has_le(&self) -> bool {
        true
    }
    fn le(&self, a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> PyResult<bool> {
        rich_le(a, b)
    }
    /// A tuple like the C classifier's (test_nytuplelike looks at it).
    fn data<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let items = [
            self.hv.bind(py).as_any(),
            self.rg.bind(py).as_any(),
            self.rel.bind(py).as_any(),
            self.memokind.bind(py).as_any(),
            self.memorel.bind(py).as_any(),
            self.memorel_stw.bind(py).as_any(),
        ];
        Ok(PyTuple::new(py, items)?.into_any())
    }
    fn traverse(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.hv)?;
        visit.call(&self.rg)?;
        visit.call(&self.rel)?;
        visit.call(&self.memokind)?;
        visit.call(&self.memorel)?;
        visit.call(&self.memorel_stw)
    }
}

/// `HV.cli_inrel(referrers, memokind, memorel, memorel_stw)`: classifier by
/// incoming relations.
pub unsafe extern "C" fn hv_cli_inrel(hv: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    unsafe {
        raw_method(hv, args, |hv, args| {
            let py = hv.py();
            let (rg, memokind, memorel, memorel_stw): (Bound<'_, NodeGraph>, Bound<'_, PyDict>, Bound<'_, PyDict>, Bound<'_, PyDict>) = args.extract()?;
            let imp = CliInrel {
                hv: hv.clone().unbind(),
                rg: rg.unbind(),
                rel: Relation::new(py, 1, py.None())?.unbind(),
                memokind: memokind.unbind(),
                memorel: memorel.unbind(),
                memorel_stw: memorel_stw.unbind(),
            };
            ObjectClassifier::new(py, imp)
        })
    }
}
