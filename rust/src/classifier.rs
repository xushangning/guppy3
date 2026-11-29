//! ObjectClassifier: the objects the `HV.cli_*` factory methods return
//! (src/heapy/classifier.c). Each kind of classifier implements
//! [`Classify`] in a submodule, whose `new` the HeapView method calls;
//! ObjectClassifier wraps it for Python.

pub mod and;
pub mod dictof;
pub mod findex;
pub mod inrel;
pub mod prod;
pub mod rcs;
pub mod simple;
pub mod user;

use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use pyo3::{PyTraverseError, PyVisit};

use crate::gil::GilCell;
use crate::heapview::HeapView;
use crate::iterate::{for_each_item, materialize_ordered};
use crate::nodegraph::NodeGraph;
use crate::sets::NodeSet;
use crate::visit::CONTINUE;

/// A way of classifying objects into kinds.
pub trait Classify: Send + Sync + 'static {
    /// The kind of `obj`.
    fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>>;

    /// Whether `memoized_kind` does more than return its argument.
    fn has_memoized_kind(&self) -> bool {
        false
    }

    /// The canonical object for a kind equal to `kind` (the one `classify`
    /// returns), so kinds can be compared by identity.
    fn memoized_kind<'py>(&self, kind: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        Ok(kind.clone())
    }

    /// Whether kinds are ordered (`le` is defined), beyond equality.
    fn has_le(&self) -> bool {
        false
    }

    /// Kind `a` is a subkind of, or equal to, kind `b`.
    fn le(&self, _a: &Bound<'_, PyAny>, _b: &Bound<'_, PyAny>) -> PyResult<bool> {
        Err(PyValueError::new_err("This classifier supports only equality selection."))
    }

    /// The classifier's data as Python sees it (`C.self`).
    fn data<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>>;

    /// Visit the Python objects held, for the GC.
    fn traverse(&self, visit: &PyVisit<'_>) -> Result<(), PyTraverseError>;
}

/// The comparison operators of `select` and `cli_findex`, numbered as in
/// classifier.h (CLI_LT ... CLI_GE).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmp {
    Lt = 0,
    Le = 1,
    Eq = 2,
    Ne = 3,
    Gt = 4,
    Ge = 5,
}

impl Cmp {
    /// The operator named by a string (< <= == != > >=).
    pub fn parse(s: &Bound<'_, PyAny>) -> PyResult<Cmp> {
        let s = s.cast::<pyo3::types::PyString>().map_err(|_| PyTypeError::new_err("Compare argument must be a string."))?;
        Ok(match s.to_str()? {
            "<" => Cmp::Lt,
            "<=" => Cmp::Le,
            "==" => Cmp::Eq,
            "!=" => Cmp::Ne,
            ">" => Cmp::Gt,
            ">=" => Cmp::Ge,
            _ => return Err(PyValueError::new_err("Compare argument must be one of < <= == != > >=")),
        })
    }
}

#[pyclass(module = "guppy.heapy.heapyc", name = "ObjectClassifier", frozen, immutable_type)]
// The exact C docstring (trailing newline); `///` would not preserve it.
#[doc = "This is the type of objects created by the hv_cli_* factory methods of\nHeapView objects. See HeapView.__doc__ and the factory methods for the\ndifferent kinds of classifiers that are supported.\n"]
pub struct ObjectClassifier {
    /// None once cleared by the GC.
    imp: GilCell<Option<Box<dyn Classify>>>,
}

impl ObjectClassifier {
    pub fn new<'py>(py: Python<'py>, imp: impl Classify) -> PyResult<Bound<'py, ObjectClassifier>> {
        Bound::new(py, ObjectClassifier { imp: GilCell::new(Some(Box::new(imp))) })
    }

    fn with<R>(&self, py: Python<'_>, f: impl FnOnce(&dyn Classify) -> PyResult<R>) -> PyResult<R> {
        // A shared borrow: classifiers nest and re-enter freely; only the
        // GC's clear takes the value out.
        let imp = self.imp.borrow(py);
        match imp.as_deref() {
            Some(imp) => f(imp),
            None => Err(PyValueError::new_err("classifier has been cleared")),
        }
    }

    pub fn classify<'py>(&self, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        self.with(obj.py(), |c| c.classify(obj))
    }

    pub fn memoized_kind<'py>(&self, kind: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        self.with(kind.py(), |c| c.memoized_kind(kind))
    }

    pub fn has_memoized_kind(&self, py: Python<'_>) -> bool {
        self.with(py, |c| Ok(c.has_memoized_kind())).unwrap_or(false)
    }

    fn has_le(&self, py: Python<'_>) -> bool {
        self.with(py, |c| Ok(c.has_le())).unwrap_or(false)
    }

    /// Compare kinds `a` and `b` with `cmp`, using `le` for the orderings.
    pub fn compare(&self, a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>, cmp: Cmp) -> PyResult<bool> {
        let le = |x: &Bound<'_, PyAny>, y: &Bound<'_, PyAny>| self.with(a.py(), |c| c.le(x, y));
        match cmp {
            Cmp::Lt | Cmp::Gt if a.is(b) => Ok(false),
            Cmp::Lt | Cmp::Le => le(a, b),
            Cmp::Eq => Ok(a.is(b)),
            Cmp::Ne => Ok(!a.is(b)),
            Cmp::Gt | Cmp::Ge => le(b, a),
        }
    }
}

#[pymethods]
impl ObjectClassifier {
    /// `C.self`, the classifier's data. pyo3 cannot name a getter after a
    /// Rust keyword, so it is looked up here, after the normal attributes.
    fn __getattr__<'py>(&self, py: Python<'py>, name: &str) -> PyResult<Bound<'py, PyAny>> {
        if name == "self" {
            return self.with(py, |c| c.data(py));
        }
        Err(pyo3::exceptions::PyAttributeError::new_err(format!("'ObjectClassifier' object has no attribute '{name}'")))
    }

    #[pyo3(name = "classify", signature = (object, /), text_signature = "($self, object, /)")]
    /// C.classify(object) -> object
    ///
    /// Return the kind of an object.
    ///
    /// The object is classified by C, to get its kind which is then returned.
    fn py_classify<'py>(&self, object: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        self.classify(object)
    }

    #[pyo3(signature = (iterable, /), text_signature = None)]
    /// C.partition(X:iterable) -> dict
    ///
    /// Return a partition of a set of objects.
    ///
    /// Each object in X is classified by C to get its kind. The partition
    /// returned is a mapping from each different kind to a list containing
    /// the objects of that kind.
    fn partition<'py>(&self, iterable: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
        let py = iterable.py();
        let map = PyDict::new(py);
        let mat = materialize_ordered(iterable)?;
        for_each_item(&mat, |obj| {
            let kind = self.classify(&obj)?;
            // kind may have a Python-level __hash__ (a metaclass from
            // cli_type), so this may run Python code.
            let list = match map.get_item(&kind)? {
                Some(l) => l,
                None => crate::util::dict_setdefault(&map, &kind, PyList::empty(py).as_any())?,
            };
            list.cast::<PyList>()?.append(&*obj)?;
            CONTINUE
        })?;
        Ok(map)
    }

    #[pyo3(signature = (object, /), text_signature = "($self, object, /)")]
    /// C.partition(X:iterable) -> dict
    ///
    /// Return a partition of a set of objects.
    ///
    /// Each object in X is classified by C to get its kind. The partition
    /// returned is a mapping from each different kind to a list containing
    /// the objects of that kind.
    fn epartition<'py>(&self, object: &Bound<'py, PyAny>) -> PyResult<Bound<'py, NodeGraph>> {
        let py = object.py();
        let emap = NodeGraph::new_empty(py)?;
        let mat = materialize_ordered(object)?;
        for_each_item(&mat, |obj| {
            let kind = self.classify(&obj)?;
            emap.get().add_edge(py, &kind, &obj);
            CONTINUE
        })?;
        Ok(emap)
    }

    #[pyo3(signature = (iterable, kind, cmp, /), text_signature = None)]
    // The exact C docstring (trailing newline, trailing spaces); `///` would not preserve it.
    #[doc = "C.select(X:iterable, kind:object, cmp:string) -> list\n\nSelect objects of a particular kind.\n\nEach object in X is classified by C to get its kind and this is\ncompared with the kind argument to determine if the object will\nbe returned in the return list. The cmp argumt tells how the\nkind of the object OK is compared to the kind argument AK \nand can be one of < <= == != > >= .\n\nThe comparison '<=' used depends on the classifier. Not all\nclassifier may have such a comparison available. The common\ncases where it is available are:\n\nFor the type classifier:\n\n    A <= B means A is a subtype of B.\n\nFor the size classifier:\n\n    A <= B means that the size A is less or equal than B.\n\nFor the referenced-by classifier:\n\n    A <= B means that A is a subset of B.\n"]
    fn select<'py>(&self, iterable: &Bound<'py, PyAny>, kind: &Bound<'py, PyAny>, cmp: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
        let py = iterable.py();
        let cmp = Cmp::parse(cmp)?;
        if !(cmp == Cmp::Eq || cmp == Cmp::Ne || self.has_le(py)) {
            return Err(PyValueError::new_err("This classifier supports only equality selection."));
        }
        let kind = self.memoized_kind(kind)?;
        let mat = materialize_ordered(iterable)?;
        let ret = PyList::empty(py);
        for_each_item(&mat, |obj| {
            if self.compare(&self.classify(&obj)?, &kind, cmp)? {
                ret.append(&*obj)?;
            }
            CONTINUE
        })?;
        Ok(ret)
    }

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        // SAFETY: tp_traverse runs with the GIL held.
        let py = unsafe { Python::assume_attached() };
        match self.imp.try_borrow(py) {
            Some(imp) => imp.as_deref().map_or(Ok(()), |c| c.traverse(&visit)),
            None => Ok(()),
        }
    }

    fn __clear__(&self) {
        // SAFETY: tp_clear runs with the GIL held.
        let py = unsafe { Python::assume_attached() };
        let old = self.imp.replace(py, None);
        drop(old);
    }
}

/// The ObjectClassifier `obj`, or the TypeError `msg`.
pub fn expect_classifier<'py>(obj: &Bound<'py, PyAny>, msg: &str) -> PyResult<Bound<'py, ObjectClassifier>> {
    obj.cast::<ObjectClassifier>().cloned().map_err(|_| PyTypeError::new_err(msg.to_owned()))
}

// ---- helpers for the classifiers ------------------------------------------------

/// A new mutable node set hidden from the HeapView (hv_mutnodeset_new).
pub fn hv_nodeset<'py>(py: Python<'py>, hv: &Py<HeapView>) -> PyResult<NodeSet<'py>> {
    hv.get().new_nodeset(py)
}

/// `a <= b` by Python comparison, the order of most classifiers' kinds.
pub fn rich_le(a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> PyResult<bool> {
    a.le(b)
}
