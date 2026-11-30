//! The inrel classifier: classifies an object by the set of relations by
//! which its referrers refer to it (src/heapy/hv_cli_rel.c).

use std::ffi::c_int;
use std::ops::ControlFlow;

use pyo3::exceptions::PyTypeError;
use pyo3::ffi::PyObject;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyInt, PyString, PyTuple};
use pyo3::{PyTraverseError, PyVisit};

use super::{hv_nodeset, rich_le, Classify, ObjectClassifier};
use crate::ffi::NyHeapRelate;
use crate::heapview::HeapView;
use crate::iterate::{for_each_item, materialize};
use crate::nodegraph::NodeGraph;
use crate::relation::Relation;
use crate::sets::NodeSet;

/// Relations with these relator types are memoized even while the world is
/// stopped (their hash and equality run no Python code).
fn should_memoize_in_stw(relator: &Bound<'_, PyAny>) -> bool {
    relator.is_none()
        || relator.is_exact_instance_of::<PyBool>()
        || relator.is_exact_instance_of::<PyInt>()
        || relator.is_exact_instance_of::<PyString>()
}

struct CliInrel {
    hv: Py<HeapView>,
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
    // SAFETY: called by a relate function, with the GIL held, on the hr of
    // the InrelVisit that CliInrel::classify passed it.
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
            for src in referrers.iter().filter(|r| !r.is_none()) {
                v.hr.src = src.as_ptr();
                // SAFETY: v.hr relates the live referrer src to obj.
                let r = unsafe { HeapView::relate_by_type(self.hv.bind(py), &mut v.hr) };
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
pub fn new<'py>(
    hv: &Bound<'py, HeapView>,
    rg: &Bound<'py, NodeGraph>,
    memokind: &Bound<'py, PyDict>,
    memorel: &Bound<'py, PyDict>,
    memorel_stw: &Bound<'py, PyDict>,
) -> PyResult<Bound<'py, ObjectClassifier>> {
    let py = hv.py();
    let imp = CliInrel {
        hv: hv.clone().unbind(),
        rg: rg.clone().unbind(),
        rel: Relation::new(py, 1, py.None())?.unbind(),
        memokind: memokind.clone().unbind(),
        memorel: memorel.clone().unbind(),
        memorel_stw: memorel_stw.clone().unbind(),
    };
    ObjectClassifier::new(py, imp)
}
