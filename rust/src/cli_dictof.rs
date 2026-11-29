//! Dict-owner classifier and the owner graph (src/heapy/hv_cli_dictof.c).

use pyo3::ffi as py;
use pyo3::ffi::PyObject;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyTuple};
use pyo3::{PyTraverseError, PyVisit};

use crate::classifier::{Classify, ObjectClassifier};
use crate::ffi::{NyHeapViewObject, NyNodeGraphObject, _PyObject_GetDictPtr};
use crate::hv_cli::{hv_struct, raw_method};
use crate::nodegraph::NodeGraph;
use crate::sets::NodeSet;
use crate::stw::StopWorld;
use crate::visit::{traverse, CONTINUE};

struct CliDictof {
    hv: Py<PyAny>,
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
pub unsafe extern "C" fn hv_cli_dictof(hv: *mut NyHeapViewObject, args: *mut PyObject) -> *mut PyObject {
    unsafe {
        raw_method(hv, args, |hv, args| {
            let (owners, ownerclassifier, notdictkind, notownedkind): (Bound<'_, NodeGraph>, Bound<'_, ObjectClassifier>, Bound<'_, PyAny>, Bound<'_, PyAny>) =
                args.extract()?;
            let imp = CliDictof {
                hv: hv.clone().unbind(),
                owners: owners.unbind(),
                ownerclassifier: ownerclassifier.unbind(),
                notdictkind: notdictkind.unbind(),
                notownedkind: notownedkind.unbind(),
            };
            ObjectClassifier::new(hv.py(), imp)
        })
    }
}

// ---- building the owner graph ------------------------------------------------

/// hv.static_types as a list, computing it (via a heap walk) if empty.
fn static_types_list<'py>(hv: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let py = hv.py();
    // SAFETY: a live HeapView; static_types is a node set it owns.
    let st = unsafe { Bound::from_borrowed_ptr(py, (*hv_struct(&hv.clone().unbind())).static_types) };
    if st.len()? == 0 {
        // SAFETY: hv_heap is the HeapView's heap() method; it fills static_types.
        unsafe { Bound::from_owned_ptr_or_err(py, crate::hv::hv_heap(hv.as_ptr().cast(), py::Py_None()))? };
    }
    // SAFETY: PySequence_List returns a new reference or NULL.
    unsafe { Bound::from_owned_ptr_or_err(py, py::PySequence_List(st.as_ptr())) }?.cast_into::<PyList>().map_err(Into::into)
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
pub fn dictof_update(hv: &Bound<'_, PyAny>, rg: &NodeGraph) -> PyResult<()> {
    let py = hv.py();
    let dictsowned = NodeSet::new(py)?;
    let static_types = static_types_list(hv)?;
    let objects = py.import("gc")?.call_method0("get_objects")?.cast_into::<PyList>()?;
    let lists = [static_types, objects];
    // SAFETY: no Python code runs below (the visits only add edges).
    let _world = unsafe { StopWorld::new() };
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

/// Raw form of [`dictof_update`] for the HeapView's update_dictowners.
pub unsafe fn hv_cli_dictof_update(hv: *mut NyHeapViewObject, rg: *mut NyNodeGraphObject) -> std::ffi::c_int {
    unsafe {
        let py = Python::assume_attached();
        let hv = Borrowed::from_ptr(py, hv.cast());
        match dictof_update(&hv, crate::nodegraph::raw(rg)) {
            Ok(()) => 0,
            Err(e) => {
                e.restore(py);
                -1
            }
        }
    }
}
