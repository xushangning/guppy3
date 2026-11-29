//! Dict-owner classifier and the owner graph (src/heapy/hv_cli_dictof.c).

use pyo3::ffi as py;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyTuple};
use pyo3::{PyTraverseError, PyVisit};

use crate::classifier::{Classify, ObjectClassifier};
use crate::ffi::_PyObject_GetDictPtr;
use crate::heapview::HeapView;
use crate::nodegraph::NodeGraph;
use crate::sets::NodeSet;
use crate::visit::{traverse, CONTINUE};

struct CliDictof {
    hv: Py<HeapView>,
    owners: Py<NodeGraph>,
    ownerclassifier: Py<ObjectClassifier>,
    notdictkind: Py<PyAny>,
    notownedkind: Py<PyAny>,
}

/// Only exact dicts can be 'owned' (DictofDict_Check).
fn is_dict(obj: &Bound<'_, PyAny>) -> bool {
    obj.is_exact_instance_of::<PyDict>()
}

impl CliDictof {
    /// Replace the owners graph with a freshly computed one.
    fn rebuild(&self, py: Python<'_>) -> PyResult<()> {
        let owners = self.owners.bind(py);
        let new_owners = NodeGraph::sibling(owners)?;
        dictof_update(self.hv.bind(py), new_owners.get())?;
        owners.get().swap(py, new_owners.get())
    }
}

impl Classify for CliDictof {
    fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = obj.py();
        if !is_dict(obj) {
            return Ok(self.notdictkind.bind(py).clone());
        }
        let owners = self.owners.get();
        for retry in [false, true] {
            if let Some(owner) = owners.targets(py, obj).into_iter().next() {
                if owner.is_none() {
                    return Ok(self.notownedkind.bind(py).clone());
                }
                return self.ownerclassifier.get().classify(&owner);
            }
            // Not in the owners graph: rebuild it once, then record the
            // dict as unowned.
            if retry {
                owners.add_edge(py, obj, &py.None().into_bound(py));
            } else {
                self.rebuild(py)?;
            }
        }
        Ok(self.notownedkind.bind(py).clone())
    }
    fn has_memoized_kind(&self) -> bool {
        true
    }
    fn memoized_kind<'py>(&self, kind: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        self.ownerclassifier.get().memoized_kind(kind)
    }
    fn data<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let items = [
            self.hv.bind(py).as_any(),
            self.owners.bind(py).as_any(),
            self.ownerclassifier.bind(py).as_any(),
            self.notdictkind.bind(py),
            self.notownedkind.bind(py),
        ];
        Ok(PyTuple::new(py, items)?.into_any())
    }
    fn traverse(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.hv)?;
        visit.call(&self.owners)?;
        visit.call(&self.ownerclassifier)?;
        visit.call(&self.notdictkind)?;
        visit.call(&self.notownedkind)
    }
}

/// `HV.cli_dictof(owners, ownerclassifier, notdictkind, notownedkind)`
pub fn new<'py>(
    hv: &Bound<'py, HeapView>,
    owners: &Bound<'py, NodeGraph>,
    ownerclassifier: &Bound<'py, ObjectClassifier>,
    notdictkind: &Bound<'py, PyAny>,
    notownedkind: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, ObjectClassifier>> {
    let imp = CliDictof {
        hv: hv.clone().unbind(),
        owners: owners.clone().unbind(),
        ownerclassifier: ownerclassifier.clone().unbind(),
        notdictkind: notdictkind.clone().unbind(),
        notownedkind: notownedkind.clone().unbind(),
    };
    ObjectClassifier::new(hv.py(), imp)
}

// ---- building the owner graph ------------------------------------------------

/// hv.static_types as a list, computing it (via a heap walk) if empty.
fn static_types_list<'py>(hv: &Bound<'py, HeapView>) -> PyResult<Bound<'py, PyList>> {
    let py = hv.py();
    let st = hv.get().static_types(py);
    if st.as_any().len()? == 0 {
        HeapView::heap(hv)?; // fills static_types
    }
    // SAFETY: PySequence_List returns a new reference or NULL.
    unsafe { Bound::from_owned_ptr_or_err(py, py::PySequence_List(st.as_any().as_ptr())) }?.cast_into::<PyList>().map_err(Into::into)
}

/// The dict at obj's dict pointer, if any.
fn dict_of<'py>(obj: &Bound<'py, PyAny>) -> Option<Bound<'py, PyAny>> {
    // SAFETY: _PyObject_GetDictPtr returns NULL or a pointer to the dict slot.
    unsafe {
        let dp = _PyObject_GetDictPtr(obj.as_ptr());
        if dp.is_null() {
            None
        } else {
            Borrowed::from_ptr_or_opt(obj.py(), *dp).map(|d| d.to_owned())
        }
    }
}

/// Fill rg with an edge from every dict to its owner: first the __dict__ of
/// every object (static types and gc objects), then None for dicts reached
/// otherwise.
pub fn dictof_update(hv: &Bound<'_, HeapView>, rg: &NodeGraph) -> PyResult<()> {
    let py = hv.py();
    let dictsowned = NodeSet::new(py)?;
    let static_types = static_types_list(hv)?;
    let objects = py.import("gc")?.call_method0("get_objects")?.cast_into::<PyList>()?;
    let lists = [static_types, objects];
    let none = py.None().into_bound(py);
    for list in &lists {
        for obj in list.iter() {
            if let Some(d) = dict_of(&obj) {
                rg.add_edge(py, &d, &obj);
                dictsowned.insert(&d)?;
            }
        }
    }
    // Record a dict that nothing has claimed as unowned (edge to None).
    let note_unowned = |obj: &Bound<'_, PyAny>| -> PyResult<()> {
        if !dictsowned.insert(obj)? {
            rg.add_edge(py, obj, &none);
        }
        Ok(())
    };
    for list in &lists {
        for obj in list.iter() {
            if obj.is(dictsowned.as_any()) {
                continue;
            }
            if is_dict(&obj) {
                note_unowned(&obj)?;
            }
            // SAFETY: type flags of a live object.
            if unsafe { py::PyObject_IS_GC(obj.as_ptr()) } != 0 {
                traverse(&obj, |r| {
                    if is_dict(&r) {
                        note_unowned(&r)?;
                    }
                    CONTINUE
                })?;
            }
        }
    }
    Ok(())
}
