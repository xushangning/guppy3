//! HeapView (src/heapy/hv.c): a view of the heap reachable from a root,
//! with per-type rules ("extra types") for sizing, traversing and relating
//! objects, and the heap walks built on them.

use std::collections::HashMap;
use std::ffi::{c_int, c_void, CStr};
use std::hash::{BuildHasherDefault, Hasher};
use std::mem::size_of;
use std::ops::ControlFlow;

use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::ffi as py;
use pyo3::ffi::{PyObject, PyTypeObject};
use pyo3::prelude::*;
use pyo3::types::{PyCapsule, PyDict, PyList, PyTuple, PyType};
use pyo3::{PyTraverseError, PyVisit};

use crate::classifier::ObjectClassifier;
use crate::ffi::{
    _PyObject_GetDictPtr, _PyObject_GetManagedDict, _PySys_GetSizeOf, NyHeapDef, NyHeapRelate, NyHeapTraverse, NyNodeSetObject, PyGC_Head,
    PyUnicode_EqualToUTF8, PyUnstable_Object_IsUniquelyReferenced, NYHR_ATTRIBUTE, NYHR_HASATTR, NYHR_INTERATTR, NYHR_LIMIT,
};
use crate::gil::GilCell;
use crate::iterate::{for_each_item, materialize};
use crate::nodegraph::NodeGraph;
use crate::sets::{is_nodeset, NodeSet};
use crate::util::py_str;
use crate::visit::{with_visitor, Flow, VisitProc, BREAK, CONTINUE};

const ALIGN_MASK: usize = size_of::<*mut c_void>() - 1;
const PY_T_OBJECT: c_int = 6; // _Py_T_OBJECT
const PY_T_OBJECT_EX: c_int = 16; // Py_T_OBJECT_EX
const PY_TPFLAGS_INLINE_VALUES: std::ffi::c_ulong = 1 << 2;
const NUM_RELA: usize = NYHR_LIMIT as usize;

// ---- the extra-type table ------------------------------------------------------

/// Hasher for type-object addresses: they are distinct and aligned, so a
/// multiplicative hash of the address is enough (and fast, which matters:
/// heap walks look up every object's type).
#[derive(Default)]
struct PtrHasher(u64);

impl Hasher for PtrHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _bytes: &[u8]) {
        unreachable!("only usize keys are hashed")
    }
    fn write_usize(&mut self, n: usize) {
        self.0 = (n as u64 >> 4).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

/// How the objects of a type are traversed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trav {
    /// By the heap definition's `traverse`.
    HeapDef,
    /// By the type's `tp_traverse`.
    Type,
    /// Not at all.
    None,
}

/// Whether objects of a type are hidden from the view.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hiding {
    Visible,
    /// Hidden if the `_hiding_tag_` slot at this offset holds the view's tag
    /// (register__hiding_tag__type).
    Tag(isize),
    /// Always (register_hidden_exact_type).
    Hidden,
}

/// The rules for one type (the C ExtraType).
#[derive(Clone, Copy)]
pub struct Xt {
    type_: *mut PyTypeObject,
    /// Never null: types without a heap definition use DEFAULT_HD.
    hd: *const NyHeapDef,
    /// For a type that got its rules from its base: the base, whose relate
    /// it falls back on after its own members.
    base: *mut PyTypeObject,
    trav: Trav,
    hiding: Hiding,
}

// SAFETY: type objects and heap definitions are static data or kept alive by
// the weak references beside them; they are only used with the GIL held.
unsafe impl Send for Xt {}

impl Xt {
    fn hd(&self) -> &NyHeapDef {
        // SAFETY: see the field.
        unsafe { &*self.hd }
    }

    fn size(&self, obj: *mut PyObject) -> usize {
        // SAFETY: the heap definition's function for objects of this type.
        unsafe { (self.hd().size.unwrap_or(hv_default_size))(obj) }
    }

    /// Traversal for objects that are not hidden: the C XT_NO code.
    fn traverses_nothing(&self) -> bool {
        self.trav == Trav::None && self.hiding == Hiding::Visible
    }
}

fn find_traverse(hd: &NyHeapDef, type_: *mut PyTypeObject) -> Trav {
    if hd.traverse.is_some() {
        Trav::HeapDef
    // SAFETY: a live type object.
    } else if unsafe { (*type_).tp_traverse.is_some() } {
        Trav::Type
    } else {
        Trav::None
    }
}

struct Entry {
    xt: Xt,
    /// A weak reference to the type whose callback removes the entry.
    weak: Py<PyAny>,
}

type Table = HashMap<usize, Entry, BuildHasherDefault<PtrHasher>>;

/// Heap definitions given at construction, turned into entries on first use
/// (the entries' weak references need the HeapView object itself).
struct HeapDefs(Vec<*const NyHeapDef>);

// SAFETY: heap definitions are static C data of heapyc or of the module
// that exported them (kept alive by sys.modules).
unsafe impl Send for HeapDefs {}

/// Heap definition for types without one: default size only.
struct DefaultHd(NyHeapDef);
// SAFETY: immutable static data.
unsafe impl Sync for DefaultHd {}

static DEFAULT_HD: DefaultHd = DefaultHd(NyHeapDef {
    flags: 0,
    type_: std::ptr::null_mut(),
    size: Some(hv_default_size),
    traverse: None,
    relate: None,
    resv3: std::ptr::null_mut(),
    resv4: std::ptr::null_mut(),
    resv5: std::ptr::null_mut(),
});

fn rootstate_type(py: Python<'_>) -> *mut PyTypeObject {
    py.get_type::<crate::rootstate::RootState>().as_type_ptr()
}

/// The heap definitions of the builtin types and of heapyc's own.
struct BuiltinHeapDefs(Vec<NyHeapDef>);
// SAFETY: immutable after creation; static type objects and functions.
unsafe impl Send for BuiltinHeapDefs {}
unsafe impl Sync for BuiltinHeapDefs {}

fn builtin_heapdefs(py: Python<'_>) -> &'static [NyHeapDef] {
    use crate::stdtypes::heapdef;
    static DEFS: std::sync::OnceLock<BuiltinHeapDefs> = std::sync::OnceLock::new();
    &DEFS
        .get_or_init(|| {
            let mut v = crate::stdtypes::std_heapdefs();
            let ng = py.get_type::<NodeGraph>().as_type_ptr();
            v.push(heapdef(
                ng,
                Some(crate::nodegraph::nodegraph_size),
                Some(crate::nodegraph::nodegraph_traverse),
                Some(crate::nodegraph::nodegraph_relate),
            ));
            v.push(heapdef(rootstate_type(py), None, Some(crate::rootstate::rootstate_traverse), Some(crate::rootstate::rootstate_relate)));
            v.push(heapdef(py.get_type::<crate::horizon::Horizon>().as_type_ptr(), None, None, None));
            BuiltinHeapDefs(v)
        })
        .0
}

/// The heap definitions of a NULL-type-terminated C array.
///
/// # Safety
/// `hd` must point to such an array.
unsafe fn heapdef_array(mut hd: *const NyHeapDef) -> Vec<*const NyHeapDef> {
    let mut v = Vec::new();
    // SAFETY: per the contract.
    unsafe {
        while !(*hd).type_.is_null() {
            v.push(hd);
            hd = hd.add(1);
        }
    }
    v
}

// ---- the HeapView class --------------------------------------------------------

#[pyclass(module = "guppy.heapy.heapyc", name = "HeapView", subclass, frozen, immutable_type)]
// The exact C docstring (trailing newline, trailing spaces); `///` would not preserve it.
#[doc = "HeapView(root, heapdefs:tuple)\n\nCreate a new HeapView object with arguments:\n\n    root        The initial value of the root member.\n    heapdefs    Definitions of specially treated extension types.\n\nA HeapView object provides methods to get memory related information\nabout the system heap and about individual objects. \n\nIt implements much of the low-level functionality for the Heapy\nsystem. It is intended to provide what can not be done at all or would\nbe much slower if programmed directly in Python. It is not intended to\nbe used directly by a user, but to be wrapped in higher level objects.\n\nSome terms that are referred to in the method descriptions:\n\nVisible objects.\n\nThe HeapView object attempts to restrict its view of the heap to only\nthe 'visible objects'. This is to make it possible to analyse the heap\nvia a Python library that inevitably itself is continually allocating\nand deallocating objects. These should be hidden from the heap view\npresented. This is primarily done via a special tag attribute, see\n'_hiding_tag_' and 'register__hiding_tag__type'. Frames can be hidden\nwith another mechanism, see 'limitframe'. For hiding all objects of a\nspecial type, 'register_hidden_exact_type' may be used. It is also\npossible to use a separate interpreter and hide its root objects, see\n'is_hiding_calling_interpreter'.\n\nClassifiers.\n\nThe methods named cli_* are factory methods that create objects of\ntype ObjectClassifier. The principal difference between classifiers is\nhow a single object is classified. The single-object classification\nfunction is available in classifier objects; it is the classify\nmethod. There are also methods that operate on collections of objects,\nnamely partition and select. These eliminate the per-object\nPython-level function call overhead that would occur if the classify\nmethod were to be called from Python for each object in a collection.\nSee also the ObjectClassifier type.\n\nIndividual size.\n\nThe individual size of an object is its individually allocated memory size. \n\nIt includes:\n\no The basic object size, as can be found out in a standard way.\no The extra memory for variable size objects.\no For GC collected objects, the size of the GC information.\no An alignment to the next highest multiple of a pointer size.\no The size of any other memory allocated that belongs to the object.\n\nSome types of objects have extra memory allocated that can not be\naccounted for in the standard way. This memory should nevertheless be\nincluded in the individual size. To determine the size of these\nobjects, special functions are needed. These are defined for standard\nbuiltin types, such as lists and dicts. Other types should be defined\nvia the heapdefs argument to the HeapView constructor.\n\nThe individual size does not include:\n\no Subobjects that are accounted for separately.\no Overhead for the memory allocation system. This varies depending\n  on the kind of memory allocator, the requested size, etc.\n"]
pub struct HeapView {
    root: GilCell<Option<Py<PyAny>>>,
    limitframe: GilCell<Option<Py<PyAny>>>,
    hiding_tag: GilCell<Option<Py<PyAny>>>,
    is_hiding_calling_interpreter: GilCell<u8>,
    /// The static (non-heap) types found by the first heap walk.
    static_types: Py<PyAny>,
    weak_type_callback: GilCell<Option<Py<PyAny>>>,
    pending_heapdefs: GilCell<Option<HeapDefs>>,
    table: GilCell<Table>,
}

/// SystemError for an object whose type was never PyType_Ready'd (NULL
/// metatype). Only tp_name is read: anything else would crash.
fn null_metatype_error(type_: *mut PyTypeObject) -> PyErr {
    pyo3::exceptions::PySystemError::new_err(format!(
        "heapy: cannot inspect an object whose type '{:.200}' (at {:p}) has a NULL metatype (ob_type); \
         the type was never PyType_Ready()'d, which is invalid. This usually means a C extension \
         statically declared a type with PyVarObject_HEAD_INIT(NULL, ...) and never readied it.",
        type_name(type_),
        type_
    ))
}

fn type_name(t: *mut PyTypeObject) -> String {
    // SAFETY: tp_name of a type object is a C string or NULL.
    unsafe {
        let n = (*t).tp_name;
        if n.is_null() {
            "<unknown>".into()
        } else {
            CStr::from_ptr(n).to_string_lossy().into_owned()
        }
    }
}

fn ob_type(obj: *mut PyObject) -> *mut PyTypeObject {
    // SAFETY: the type of a live object.
    unsafe { py::Py_TYPE(obj) }
}

impl HeapView {
    /// The HeapView behind a pointer a heap definition was given (in
    /// NyHeapTraverse.hv / NyHeapRelate.hv).
    ///
    /// # Safety
    /// `hv` must be a live HeapView.
    pub unsafe fn from_ptr<'py>(py: Python<'py>, hv: *mut PyObject) -> Bound<'py, HeapView> {
        // SAFETY: per the contract.
        unsafe { Borrowed::from_ptr(py, hv).cast_unchecked::<HeapView>().to_owned() }
    }

    /// The hiding tag as a pointer (NULL if unset), for comparisons.
    pub fn hiding_tag_ptr(&self, py: Python<'_>) -> *mut PyObject {
        self.hiding_tag.borrow(py).as_ref().map_or(std::ptr::null_mut(), |t| t.as_ptr())
    }

    pub fn hiding_tag<'py>(&self, py: Python<'py>) -> Option<Bound<'py, PyAny>> {
        self.hiding_tag.get_ref(py).map(|t| t.into_bound(py))
    }

    /// The limiting frame as a pointer (NULL if unset).
    pub fn limitframe_ptr(&self, py: Python<'_>) -> *mut PyObject {
        self.limitframe.borrow(py).as_ref().map_or(std::ptr::null_mut(), |t| t.as_ptr())
    }

    pub fn is_hiding_calling_interpreter(&self, py: Python<'_>) -> bool {
        *self.is_hiding_calling_interpreter.borrow(py) != 0
    }

    pub fn static_types<'py>(&self, py: Python<'py>) -> NodeSet<'py> {
        NodeSet::of(self.static_types.bind(py)).expect("static_types is a node set")
    }

    /// A new mutable node set hidden from this view.
    pub fn new_nodeset<'py>(&self, py: Python<'py>) -> PyResult<NodeSet<'py>> {
        NodeSet::new_hiding(py, self.hiding_tag(py).as_ref())
    }

    // ---- extra types ----

    fn weak_type_callback<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        if let Some(cb) = slf.get().weak_type_callback.get_ref(py) {
            return Ok(cb.into_bound(py));
        }
        let cb = slf.getattr("delete_extra_type")?;
        slf.get().weak_type_callback.set(py, Some(cb.clone().unbind()));
        Ok(cb)
    }

    fn insert_new(slf: &Bound<'_, Self>, xt: Xt) -> PyResult<()> {
        let py = slf.py();
        let cb = Self::weak_type_callback(slf)?;
        // SAFETY: a weak reference to a live type, with our callback.
        let weak = unsafe { Bound::from_owned_ptr_or_err(py, py::PyWeakref_NewRef(xt.type_.cast(), cb.as_ptr()))? };
        slf.get().table.borrow_mut(py).insert(xt.type_ as usize, Entry { xt, weak: weak.unbind() });
        Ok(())
    }

    /// Turn the heap definitions given at construction into entries.
    fn init_table(slf: &Bound<'_, Self>) -> PyResult<()> {
        let py = slf.py();
        let Some(HeapDefs(hds)) = slf.get().pending_heapdefs.replace(py, None) else { return Ok(()) };
        for hd in hds {
            // SAFETY: see HeapDefs.
            let hdr = unsafe { &*hd };
            let xt = Xt { type_: hdr.type_, hd, base: std::ptr::null_mut(), trav: find_traverse(hdr, hdr.type_), hiding: Hiding::Visible };
            Self::insert_new(slf, xt)?;
        }
        Ok(())
    }

    /// The rules for `type_`, created on first use.
    pub fn xt(slf: &Bound<'_, Self>, type_: *mut PyTypeObject) -> PyResult<Xt> {
        let py = slf.py();
        if let Some(e) = slf.get().table.borrow(py).get(&(type_ as usize)) {
            return Ok(e.xt);
        }
        if slf.get().pending_heapdefs.borrow(py).is_some() {
            Self::init_table(slf)?;
            return Self::xt(slf, type_);
        }
        if ob_type(type_.cast()).is_null() {
            return Err(null_metatype_error(type_));
        }
        // SAFETY: a live type object.
        let base_type = unsafe { (*type_).tp_base };
        let xt = if base_type.is_null() {
            Xt { type_, hd: &DEFAULT_HD.0, base: std::ptr::null_mut(), trav: find_traverse(&DEFAULT_HD.0, type_), hiding: Hiding::Visible }
        } else {
            let base = Self::xt(slf, base_type)?;
            // A hiding-tag registration carries over to subtypes, with the
            // base's traversal; hidden-exact-type does not.
            let (trav, hiding) = match base.hiding {
                Hiding::Tag(_) => (base.trav, base.hiding),
                _ => (find_traverse(base.hd(), type_), Hiding::Visible),
            };
            Xt { type_, hd: base.hd, base: base_type, trav, hiding }
        };
        Self::insert_new(slf, xt)?;
        Ok(xt)
    }

    fn modify_xt(slf: &Bound<'_, Self>, type_: *mut PyTypeObject, f: impl FnOnce(&mut Xt)) {
        if let Some(e) = slf.get().table.borrow_mut(slf.py()).get_mut(&(type_ as usize)) {
            f(&mut e.xt);
        }
    }

    // ---- per-object operations ----

    /// The individual size of `obj`.
    pub fn size(slf: &Bound<'_, Self>, obj: &Bound<'_, PyAny>) -> PyResult<usize> {
        let z = Self::xt(slf, ob_type(obj.as_ptr()))?.size(obj.as_ptr());
        if z == usize::MAX {
            Err(PyErr::fetch(slf.py()))
        } else {
            Ok(z)
        }
    }

    /// Whether `dict` has `_hiding_tag_` set to the view's tag. Iterates
    /// instead of looking up, since a lookup may run Python code.
    pub fn is_dict_hidden(&self, py: Python<'_>, dict: *mut PyObject) -> bool {
        let tag = self.hiding_tag_ptr(py);
        let (mut pos, mut key, mut value) = (0isize, std::ptr::null_mut(), std::ptr::null_mut());
        // SAFETY: iterating a live dict without running code.
        unsafe {
            while py::PyDict_Next(dict, &mut pos, &mut key, &mut value) != 0 {
                if py::PyUnicode_CheckExact(key) != 0 && PyUnicode_EqualToUTF8(key, c"_hiding_tag_".as_ptr()) != 0 {
                    return value == tag;
                }
            }
        }
        false
    }

    /// Whether `obj` is hidden from the view: by a _hiding_tag_ slot or dict
    /// entry, by registration as a hidden type, or being the RootState.
    pub fn is_obj_hidden(slf: &Bound<'_, Self>, obj: *mut PyObject) -> PyResult<bool> {
        let py = slf.py();
        let type_ = ob_type(obj);
        Ok(match Self::xt(slf, type_)?.hiding {
            // SAFETY: the slot at the registered offset of an instance.
            Hiding::Tag(offs) => unsafe { *obj.cast::<u8>().offset(offs).cast::<*mut PyObject>() == slf.get().hiding_tag_ptr(py) },
            Hiding::Hidden => true,
            _ if type_ == rootstate_type(py) => true, // see Notes Apr 20 2005
            _ => {
                // SAFETY: the dict slot of a live object, if it has one.
                let dp = unsafe { _PyObject_GetDictPtr(obj) };
                // SAFETY: as above.
                !dp.is_null() && unsafe { !(*dp).is_null() && slf.get().is_dict_hidden(py, *dp) }
            }
        })
    }

    /// Traverse `obj` with C-convention `visit`: 0, or the first non-zero
    /// result of visit, or -1 with an exception set.
    ///
    /// # Safety
    /// `obj` must be a live object; `visit` and `arg` a valid visitproc pair.
    pub unsafe fn traverse_raw(slf: &Bound<'_, Self>, obj: *mut PyObject, visit: VisitProc, arg: *mut c_void) -> c_int {
        let py = slf.py();
        let xt = match Self::xt(slf, ob_type(obj)) {
            Ok(xt) => xt,
            Err(e) => {
                e.restore(py);
                return -1;
            }
        };
        // SAFETY: per the contract.
        unsafe { Self::xt_traverse_raw(slf, &xt, obj, visit, arg) }
    }

    unsafe fn xt_traverse_raw(slf: &Bound<'_, Self>, xt: &Xt, obj: *mut PyObject, visit: VisitProc, arg: *mut c_void) -> c_int {
        let py = slf.py();
        let t = ob_type(obj);
        // SAFETY: type flags and dict of a live object.
        unsafe {
            if (*t).tp_flags & py::Py_TPFLAGS_MANAGED_DICT != 0 {
                // There is no way to tell managed-dict entries from other
                // references, so materialize the dict to keep results stable.
                _PyObject_GetDictPtr(obj);
                if (*t).tp_flags & PY_TPFLAGS_INLINE_VALUES != 0 {
                    // PyObject_VisitManagedDict would visit the inline values,
                    // not the dict: visit the dict here, and skip a hidden
                    // object entirely, since tp_traverse would ignore its tag.
                    let dict: *mut PyObject = _PyObject_GetManagedDict(obj).cast();
                    if !dict.is_null() {
                        let r = visit(dict, arg);
                        if r != 0 {
                            return r;
                        }
                        if slf.get().is_dict_hidden(py, dict) {
                            return 0;
                        }
                    }
                }
            }
            match xt.hiding {
                Hiding::Hidden => return 0,
                Hiding::Tag(offs) if *obj.cast::<u8>().offset(offs).cast::<*mut PyObject>() == slf.get().hiding_tag_ptr(py) => return 0,
                _ => {}
            }
            match xt.trav {
                Trav::None => 0,
                Trav::Type => ((*t).tp_traverse.expect("type without tp_traverse"))(obj, visit, arg),
                Trav::HeapDef => {
                    let mut ta = NyHeapTraverse {
                        flags: 0,
                        hv: slf.as_ptr(),
                        obj,
                        arg,
                        visit: Some(visit),
                        _hiding_tag_: slf.get().hiding_tag_ptr(py),
                    };
                    // Let pending signals (Ctrl-C) interrupt a long walk. A
                    // handler may run Python code that frees obj, which the
                    // walk holds only borrowed: keep it alive meanwhile.
                    py::Py_INCREF(obj);
                    let r =
                        if py::PyErr_CheckSignals() == -1 { -1 } else { (xt.hd().traverse.expect("heapdef without traverse"))(&mut ta) };
                    py::Py_DECREF(obj);
                    r
                }
            }
        }
    }

    /// Call `f` on each object `obj` refers to, as this view sees it.
    /// Returns whether `f` let the walk finish.
    pub fn traverse<'py>(
        slf: &Bound<'py, Self>,
        obj: &Bound<'py, PyAny>,
        f: impl FnMut(Borrowed<'_, 'py, PyAny>) -> Flow,
    ) -> PyResult<bool> {
        // SAFETY: a live object, and with_visitor's visitproc pair.
        with_visitor(slf.py(), f, |visit, arg| unsafe { Self::traverse_raw(slf, obj.as_ptr(), visit, arg) })
    }

    /// Report the relations from hr.src to hr.tgt to hr.visit, C style
    /// (-1 with an exception set on error).
    ///
    /// # Safety
    /// `hr` must be a valid NyHeapRelate whose hv is a HeapView.
    pub unsafe fn std_relate(hr: *mut NyHeapRelate) -> c_int {
        // SAFETY: per the contract.
        unsafe {
            let py = Python::assume_attached();
            let slf = Self::from_ptr(py, (*hr).hv);
            let src_type = ob_type((*hr).src);
            let xt = match Self::xt(&slf, src_type) {
                Ok(xt) => xt,
                Err(e) => {
                    e.restore(py);
                    return -1;
                }
            };
            if src_type.cast() == (*hr).tgt && ((*hr).visit.expect("NULL relate visit"))(NYHR_INTERATTR, py_str("ob_type"), hr) != 0 {
                return 0;
            }
            Self::xt_relate(&slf, xt, hr)
        }
    }

    /// Relate hr.src to hr.tgt by the rules of src's type (without the
    /// ob_type relation std_relate adds).
    ///
    /// # Safety
    /// As [`HeapView::std_relate`], for this view.
    pub unsafe fn relate_by_type(slf: &Bound<'_, Self>, hr: *mut NyHeapRelate) -> c_int {
        // SAFETY: per the contract.
        let src_type = ob_type(unsafe { (*hr).src });
        match Self::xt(slf, src_type) {
            // SAFETY: as above.
            Ok(xt) => unsafe { Self::xt_relate(slf, xt, hr) },
            Err(e) => {
                e.restore(slf.py());
                -1
            }
        }
    }

    unsafe fn xt_relate(slf: &Bound<'_, Self>, xt: Xt, hr: *mut NyHeapRelate) -> c_int {
        // SAFETY: per std_relate's contract.
        unsafe {
            if !xt.base.is_null() {
                // Subtypes: their own members, then the base type's relate.
                if member_relate(hr, xt.type_) {
                    return 1;
                }
                return match Self::xt(slf, xt.base) {
                    Ok(base) => Self::xt_relate(slf, base, hr),
                    Err(e) => {
                        e.restore(slf.py());
                        -1
                    }
                };
            }
            match xt.hd().relate {
                Some(relate) => relate(hr),
                None => default_relate(xt.type_, hr),
            }
        }
    }

    // ---- walks ----

    /// Remove the hidden objects from a result set.
    fn remove_hidden(slf: &Bound<'_, Self>, ns: &NodeSet<'_>) -> PyResult<()> {
        let mut hidden = Vec::new();
        ns.for_each(|obj| {
            if Self::is_obj_hidden(slf, obj.as_ptr())? {
                hidden.push(obj.to_owned());
            }
            CONTINUE
        })?;
        for obj in hidden {
            ns.remove(&obj)?;
        }
        Ok(())
    }

    /// The visible objects reachable from the root.
    pub fn heap<'py>(slf: &Bound<'py, Self>) -> PyResult<NodeSet<'py>> {
        let py = slf.py();
        let visited = slf.get().new_nodeset(py)?;
        let mut stack: Vec<Bound<'py, PyAny>> = Vec::new();
        let rootstate_type = rootstate_type(py);
        let rec = |obj: Borrowed<'_, 'py, PyAny>, stack: &mut Vec<Bound<'py, PyAny>>| -> PyResult<()> {
            // Detect a NULL metatype before is_obj_hidden() introspects the
            // type, so the walk raises instead of segfaulting.
            let type_ = ob_type(obj.as_ptr());
            if ob_type(type_.cast()).is_null() {
                return Err(null_metatype_error(type_));
            }
            if Self::is_obj_hidden(slf, obj.as_ptr())? && type_ != rootstate_type {
                return Ok(());
            }
            if !visited.insert(&obj)? {
                stack.push(obj.to_owned());
            }
            Ok(())
        };
        if let Some(root) = slf.get().root.get_ref(py) {
            rec(root.bind_borrowed(py), &mut stack)?;
        }
        while let Some(obj) = stack.pop() {
            Self::traverse(slf, &obj, |child| rec(child, &mut stack).map(|()| ControlFlow::Continue(())))?;
        }
        Self::remove_hidden(slf, &visited)?;
        let static_types = slf.get().static_types(py);
        if static_types.as_any().len()? == 0 {
            visited.for_each(|obj| {
                if let Ok(t) = obj.cast::<PyType>() {
                    // SAFETY: flags of a live type.
                    if unsafe { (*t.as_type_ptr()).tp_flags } & py::Py_TPFLAGS_HEAPTYPE == 0 {
                        static_types.insert(&obj)?;
                    }
                }
                CONTINUE
            })?;
        }
        Ok(visited)
    }

    /// Call `f` for every object reachable from the root, hidden ones too,
    /// until it breaks.
    pub fn iterate<'py>(slf: &Bound<'py, Self>, mut f: impl FnMut(Borrowed<'_, 'py, PyAny>) -> Flow) -> PyResult<bool> {
        let py = slf.py();
        let seen = NodeSet::new(py)?;
        let mut stack: Vec<Bound<'py, PyAny>> = Vec::new();
        let mut stopped = false;
        let mut rec = |obj: Borrowed<'_, 'py, PyAny>, stack: &mut Vec<Bound<'py, PyAny>>| -> Flow {
            // Objects with a single reference can only be reached once.
            // SAFETY: a live object.
            if unsafe { PyUnstable_Object_IsUniquelyReferenced(obj.as_ptr()) } == 0 && seen.insert(&obj)? {
                return CONTINUE;
            }
            if f(obj)?.is_break() {
                stopped = true;
                return BREAK;
            }
            stack.push(obj.to_owned());
            CONTINUE
        };
        if let Some(root) = slf.get().root.get_ref(py) {
            if rec(root.bind_borrowed(py), &mut stack)?.is_break() {
                return Ok(false);
            }
        }
        while let Some(obj) = stack.pop() {
            if !Self::traverse(slf, &obj, |child| rec(child, &mut stack))? {
                return Ok(false);
            }
        }
        Ok(!stopped)
    }
}

/// Relations through the object members (tp_members) of `type_`.
///
/// # Safety
/// `r` must be valid, with src an instance of `type_`.
unsafe fn member_relate(r: *mut NyHeapRelate, type_: *mut PyTypeObject) -> bool {
    // SAFETY: per the contract.
    unsafe {
        let v = (*r).src;
        let mut mp = (*type_).tp_members;
        if mp.is_null() {
            return false;
        }
        while !(*mp).name.is_null() {
            let m = &*mp;
            if (m.type_code == PY_T_OBJECT_EX || m.type_code == PY_T_OBJECT)
                && *v.cast::<u8>().offset(m.offset).cast::<*mut PyObject>() == (*r).tgt
                && ((*r).visit.expect("NULL relate visit"))(NYHR_ATTRIBUTE, py::PyUnicode_FromString(m.name), r) != 0
            {
                return true;
            }
            mp = mp.add(1);
        }
        false
    }
}

/// Members, then the instance __dict__ and its items.
///
/// # Safety
/// As [`member_relate`].
unsafe fn default_relate(type_: *mut PyTypeObject, r: *mut NyHeapRelate) -> c_int {
    // SAFETY: per the contract.
    unsafe {
        if member_relate(r, type_) {
            return 1;
        }
        let dictptr = _PyObject_GetDictPtr((*r).src);
        if !dictptr.is_null() {
            if *dictptr == (*r).tgt
                && ((*r).visit.expect("NULL relate visit"))(NYHR_ATTRIBUTE, py::PyUnicode_FromString(c"__dict__".as_ptr()), r) != 0
            {
                return 1;
            }
            if crate::stdtypes::dict_relate_kv(r, *dictptr, NYHR_HASATTR as c_int, NYHR_ATTRIBUTE as c_int) != 0 {
                return 1;
            }
        }
        0
    }
}

/// Size of an object without a heap definition: sys.getsizeof, or the
/// basic+item size for objects that do not support it.
pub unsafe extern "C" fn hv_default_size(obj: *mut PyObject) -> usize {
    // SAFETY: called by heapy with a live object and the GIL held.
    unsafe {
        if !py::PyErr_Occurred().is_null() {
            return usize::MAX;
        }
        let z = _PySys_GetSizeOf(obj);
        if py::PyErr_Occurred().is_null() || py::PyErr_ExceptionMatches(py::PyExc_TypeError) == 0 {
            return z;
        }
        py::PyErr_Clear();
        let t = py::Py_TYPE(obj);
        let mut z = (*t).tp_basicsize as usize;
        if (*t).tp_itemsize != 0 {
            let itemsize = (*t).tp_itemsize.unsigned_abs(); // negative for int
            z += py::Py_SIZE(obj) as usize * itemsize;
            z = (z + ALIGN_MASK) & !ALIGN_MASK;
        }
        if py::PyObject_IS_GC(obj) != 0 {
            z += size_of::<PyGC_Head>();
        }
        z
    }
}

/// The heap definitions of a `heapdefs` tuple of `<package>._NyHeapDefs_`
/// capsules.
fn capsule_heapdefs(heapdefs: &Bound<'_, PyTuple>) -> PyResult<Vec<*const NyHeapDef>> {
    let mut v = Vec::new();
    for obj in heapdefs.iter() {
        let cap = obj.cast_exact::<PyCapsule>().map_err(|_| PyTypeError::new_err("heapdefs must be a capsule object"))?;
        // SAFETY: the name of a live capsule.
        let name = unsafe { py::PyCapsule_GetName(cap.as_ptr()) };
        // SAFETY: as above; a non-NULL name is a C string.
        if name.is_null() || !unsafe { CStr::from_ptr(name) }.to_bytes().ends_with(b"._NyHeapDefs_") {
            return Err(PyTypeError::new_err("heapdefs must be named <package name>._NyHeapDefs_"));
        }
        // SAFETY: as above.
        let hd = unsafe { py::PyCapsule_GetPointer(cap.as_ptr(), name) }.cast::<NyHeapDef>();
        if hd.is_null() {
            return Err(PyErr::fetch(heapdefs.py()));
        }
        // SAFETY: such capsules hold a NULL-type-terminated heapdef array.
        v.extend(unsafe { heapdef_array(hd) });
    }
    Ok(v)
}

/// A visit closure: insert into `ns`.
fn insert_into<'a, 'py>(ns: &'a NodeSet<'py>) -> impl FnMut(Borrowed<'_, 'py, PyAny>) -> Flow + 'a {
    move |obj| ns.insert(&obj).map(|_| ControlFlow::Continue(()))
}

#[repr(C)]
struct RelateVisit<'py> {
    hr: NyHeapRelate, // must be first: the callback gets &hr
    py: Python<'py>,
    relas: [Vec<Bound<'py, PyAny>>; NUM_RELA],
    error: Option<PyErr>,
}

unsafe extern "C" fn relate_visit(relatype: u32, relator: *mut PyObject, arg: *mut NyHeapRelate) -> c_int {
    // SAFETY: called by a relate function, with the GIL held, on the hr of
    // the RelateVisit that HeapView.relate passed it.
    crate::guard::ffi_guard(|| unsafe {
        // SAFETY: arg is the hr at the start of a RelateVisit.
        let v = &mut *arg.cast::<RelateVisit<'_>>();
        let py = v.py;
        // The relate function passes a new reference, or NULL.
        let relator = match Bound::from_owned_ptr_or_opt(py, relator) {
            Some(r) => r,
            None => match PyErr::take(py) {
                Some(e) => {
                    v.error = Some(e);
                    return -1;
                }
                None => py.None().into_bound(py),
            },
        };
        match v.relas.get_mut(relatype as usize) {
            Some(list) => {
                list.push(relator);
                0
            }
            None => {
                v.error = Some(pyo3::exceptions::PySystemError::new_err("conf_relate_visit: invalid relation type"));
                -1
            }
        }
    })
}

/// One `update_referrers` work item.
enum Step<'py> {
    Enter(Bound<'py, PyAny>),
    Leave,
}

#[pymethods]
impl HeapView {
    #[new]
    #[pyo3(signature = (root, heapdefs), text_signature = None)]
    fn py_new(py: Python<'_>, root: Py<PyAny>, heapdefs: &Bound<'_, PyTuple>) -> PyResult<Self> {
        let mut hds: Vec<*const NyHeapDef> = builtin_heapdefs(py).iter().map(|h| h as *const NyHeapDef).collect();
        hds.extend(capsule_heapdefs(heapdefs)?);
        let mut seen = std::collections::HashSet::new();
        for &hd in &hds {
            // SAFETY: see HeapDefs.
            let t = unsafe { (*hd).type_ };
            if !seen.insert(t as usize) {
                return Err(PyValueError::new_err(format!("Duplicate heap definition for type '{:.50}'", type_name(t))));
            }
        }
        Ok(HeapView {
            root: GilCell::new(Some(root)),
            limitframe: GilCell::new(None),
            hiding_tag: GilCell::new(Some(py.None())),
            is_hiding_calling_interpreter: GilCell::new(0),
            static_types: NodeSet::new(py)?.into_any().unbind(),
            weak_type_callback: GilCell::new(None),
            pending_heapdefs: GilCell::new(Some(HeapDefs(hds))),
            table: GilCell::new(Table::default()),
        })
    }

    // ---- attributes ----

    #[getter(_hiding_tag_)]
    // The exact C docstring (trailing newline); `///` would not preserve it.
    #[doc = "HV._hiding_tag_\n\nThe hiding tag defining what objects are hidden from the view defined\nby HV. Objects that contain a _hiding_tag_ object which is identical\nto HV._hiding_tag_, will be hidden from view, in the following cases:\n\no The object is of a type that has been registered for hiding\n    via _hiding_tag, or is of a subtype of such a type.\n\no The object is of instance type. Such an object will be checked\n    for a _hiding_tag_ item in its __dict__.\n"]
    fn get_hiding_tag(&self, py: Python<'_>) -> Py<PyAny> {
        self.hiding_tag.get_ref(py).unwrap_or_else(|| py.None())
    }

    #[setter(_hiding_tag_)]
    fn set_hiding_tag(&self, py: Python<'_>, value: Py<PyAny>) {
        self.hiding_tag.set(py, Some(value));
    }

    #[deleter(_hiding_tag_)]
    fn del_hiding_tag(&self, py: Python<'_>) {
        self.hiding_tag.set(py, None);
    }

    #[getter(is_hiding_calling_interpreter)]
    /// HV.is_hiding_calling_interpreter : boolean kind
    ///
    /// If True, the data of the interpreter using the HV will be hidden from
    /// the heap view as seen from RootState.
    ///
    /// This is used when multiple Python interpreters are used. One
    /// interpreter will be monitoring the operation of the other
    /// interpreter(s). It would set is_hiding_calling_interpreter to True in
    /// the HV it is using. Its own data will then be hidden from view, making
    /// memory leak detection more practical.
    fn get_is_hiding_calling_interpreter(&self, py: Python<'_>) -> u8 {
        *self.is_hiding_calling_interpreter.borrow(py)
    }

    #[setter(is_hiding_calling_interpreter)]
    fn set_is_hiding_calling_interpreter(&self, py: Python<'_>, value: u8) {
        *self.is_hiding_calling_interpreter.borrow_mut(py) = value;
    }

    #[getter(root)]
    /// HV.root
    ///
    /// An object that is used as the starting point when traversing the
    /// heap. It is normally set to the special RootState object, which has
    /// special functionality for finding the objects in the internals of the
    /// Python interpreter structures. It can be set to any other object,
    /// especially for test purposes.
    ///
    /// See also: RootState
    fn get_root(&self, py: Python<'_>) -> Py<PyAny> {
        self.root.get_ref(py).unwrap_or_else(|| py.None())
    }

    #[setter(root)]
    fn set_root(&self, py: Python<'_>, value: Py<PyAny>) {
        self.root.set(py, Some(value));
    }

    #[deleter(root)]
    fn del_root(&self, py: Python<'_>) {
        self.root.set(py, None);
    }

    #[getter(static_types)]
    /// HV.static_types : NodeSet, read only
    ///
    /// The 'static types' that have been found.
    ///
    /// The static types are the type objects that are not heap allocated, but
    /// are defined directly in C code. HeapView searches for these among all
    /// reachable objects (at a suitable time or as needed).
    fn get_static_types(&self, py: Python<'_>) -> Py<PyAny> {
        self.static_types.clone_ref(py)
    }

    #[getter(limitframe)]
    /// HV.limitframe : frame | None
    ///
    /// The traversal limiting frame.
    ///
    /// If limitframe is set to a frame object, the frames that are more
    /// recently entered than limitframe will be hidden when traversing the
    /// heap from the root RootState. It will start traversing from limitframe
    /// rather than from the most recent frame as it would otherwise do.
    fn get_limitframe(&self, py: Python<'_>) -> Py<PyAny> {
        self.limitframe.get_ref(py).unwrap_or_else(|| py.None())
    }

    #[setter(limitframe)]
    fn set_limitframe(&self, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let py = value.py();
        if value.is_none() {
            self.limitframe.set(py, None);
        // SAFETY: a type check of a live object.
        } else if unsafe { py::PyFrame_Check(value.as_ptr()) } != 0 {
            self.limitframe.set(py, Some(value.clone().unbind()));
        } else {
            return Err(PyTypeError::new_err("set_limitframe: frame or None expected"));
        }
        Ok(())
    }

    #[deleter(limitframe)]
    fn del_limitframe(&self, py: Python<'_>) {
        self.limitframe.set(py, None);
    }

    // ---- classifiers ----

    #[pyo3(signature = (classifiers, memo, /), text_signature = None)]
    // The exact C docstring (trailing newline); `///` would not preserve it.
    #[doc = "HV.cli_and(classifiers, memo) -> ObjectClassifier\n\nReturn a classifier that combines the classifications of other classifiers.\n\nThe classification returned from the returned classifier is a tuple containing\nthe classifications from the classifiers in the classifiers argument.\n"]
    fn cli_and<'py>(
        slf: &Bound<'py, Self>,
        classifiers: &Bound<'py, PyTuple>,
        memo: &Bound<'py, PyDict>,
    ) -> PyResult<Bound<'py, ObjectClassifier>> {
        crate::classifier::and::new(slf, classifiers, memo)
    }

    #[pyo3(signature = (owners, ownerclassifier, notdictkind, notownedkind, /), text_signature = None)]
    // The exact C docstring (trailing newline, trailing spaces); `///` would not preserve it.
    #[doc = "HV.cli_dictof(owners, ownerclassifier, notdictkind, notownedkind) -> ObjectClassifier\n\nReturn a classifier, that classifies by \"Dict Owner\".\n\nThe classification of an object is the notdictkind,\nunless the object is a dict object.  If the dict is 'owned' by some owner,\nthe classification will be \nthe class (as by the ownerclass argument ) of its owner.\nIf it is not owned, the returned kind will be notowned argument.\nArguments:\n\n    owners      A NodeGraph object used to map each dict object to\n                its owner, or to None if it has no owner. The\n                graph will be automatically updated, from heap\n                information defined by HV, whenever an attempt\n                is made to classify a dict that maps to nothing.\n\n\n    ownerclassifier\n    notdictkind\n    notownedkind\n"]
    fn cli_dictof<'py>(
        slf: &Bound<'py, Self>,
        owners: &Bound<'py, NodeGraph>,
        ownerclassifier: &Bound<'py, ObjectClassifier>,
        notdictkind: &Bound<'py, PyAny>,
        notownedkind: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, ObjectClassifier>> {
        crate::classifier::dictof::new(slf, owners, ownerclassifier, notdictkind, notownedkind)
    }

    #[pyo3(signature = (alts, memo, /), text_signature = None)]
    // The exact C docstring (trailing newline); `///` would not preserve it.
    #[doc = "HV.cli_findex(tuple, memo) -> ObjectClassifier\n"]
    fn cli_findex<'py>(
        slf: &Bound<'py, Self>,
        alts: &Bound<'py, PyTuple>,
        memo: &Bound<'py, PyDict>,
    ) -> PyResult<Bound<'py, ObjectClassifier>> {
        crate::classifier::findex::new(slf, alts, memo)
    }

    #[pyo3(signature = (*_args), text_signature = None)]
    /// HV.cli_id() -> ObjectClassifier
    ///
    /// Return a classifier that classifies by identity.
    ///
    /// The classification of an object is the object itself.
    fn cli_id<'py>(slf: &Bound<'py, Self>, _args: &Bound<'py, PyTuple>) -> PyResult<Bound<'py, ObjectClassifier>> {
        crate::classifier::simple::new_id(slf)
    }

    #[pyo3(signature = (*_args), text_signature = None)]
    /// HV.cli_idset() -> ObjectClassifier
    ///
    /// Return a classifier that classifies by set of identity.
    ///
    /// The classification of an object is a singleton immnodeset containing the object itself.
    fn cli_idset<'py>(slf: &Bound<'py, Self>, _args: &Bound<'py, PyTuple>) -> PyResult<Bound<'py, ObjectClassifier>> {
        crate::classifier::simple::new_idset(slf)
    }

    #[pyo3(signature = (memo, /), text_signature = None)]
    /// HV.cli_indisize(memo) -> ObjectClassifier
    ///
    /// Return a classifier that classifies by "individual size".
    ///
    /// The classification of each object is an int, containing the
    /// object's individual memory size. The argument is:
    ///
    ///     memo        A dict used to memoize the classification objects.
    fn cli_indisize<'py>(slf: &Bound<'py, Self>, memo: &Bound<'py, PyDict>) -> PyResult<Bound<'py, ObjectClassifier>> {
        crate::classifier::simple::new_indisize(slf, memo)
    }

    #[pyo3(signature = (referrers, memokind, memorel, memorel_stw, /), text_signature = None)]
    // The exact C docstring (trailing newline); `///` would not preserve it.
    #[doc = "HV.cli_inrel(referrers, memo) -> ObjectClassifier\n\nReturn a classifier that classifes by \"incoming relations\".\n\nThe classification of an object is the set of incoming relations.\n\n    referrers   A NodeGraph object used to\n                map each object to its referrers.\n\n    memo        A dict object used to\n                memoize the classification sets.\n"]
    fn cli_inrel<'py>(
        slf: &Bound<'py, Self>,
        referrers: &Bound<'py, NodeGraph>,
        memokind: &Bound<'py, PyDict>,
        memorel: &Bound<'py, PyDict>,
        memorel_stw: &Bound<'py, PyDict>,
    ) -> PyResult<Bound<'py, ObjectClassifier>> {
        crate::classifier::inrel::new(slf, referrers, memokind, memorel, memorel_stw)
    }

    #[pyo3(text_signature = "($self, /)")]
    /// HV.cli_none() -> ObjectClassifier
    ///
    /// Return a classifier that classifies all objects the same.
    ///
    /// The classification of each object is None.
    fn cli_none<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, ObjectClassifier>> {
        crate::classifier::simple::new_none(slf)
    }

    #[pyo3(signature = (memo, /), text_signature = None)]
    // The exact C docstring (trailing newline); `///` would not preserve it.
    #[doc = "HV.cli_prod(memo) -> ObjectClassifier\n\nReturn a classifier that classifes by \"producer\".\n\nThe classification of an object is the file name and line number\nin which the object is produced (allocated).\n\n    memo        A dict object used to\n                memoize the classification sets.\n"]
    fn cli_prod<'py>(slf: &Bound<'py, Self>, memo: &Bound<'py, PyDict>) -> PyResult<Bound<'py, ObjectClassifier>> {
        crate::classifier::prod::new(slf, memo)
    }

    #[pyo3(signature = (referrers, classifier, memo, /), text_signature = None)]
    // The exact C docstring (trailing newline); `///` would not preserve it.
    #[doc = "HV.cli_rcs(referrers, classifier, memo) -> ObjectClassifier\n\nReturn a classifier that classifies by \"Referrer Classification Set\".\n\nThe classification of an object is the classifications of its\nreferrers, collected in an immutable NodeSet object. Arguments:\n\n    referrers   A NodeGraph object used to\n                map each object to its referrers.\n\n    classifier  A ObjectClassifier object used to\n                classify each referrer.\n\n    memo        A dict object used to\n                memoize the classification sets.\n"]
    fn cli_rcs<'py>(
        slf: &Bound<'py, Self>,
        referrers: &Bound<'py, NodeGraph>,
        classifier: &Bound<'py, ObjectClassifier>,
        memo: &Bound<'py, PyDict>,
    ) -> PyResult<Bound<'py, ObjectClassifier>> {
        crate::classifier::rcs::new(slf, referrers, classifier, memo)
    }

    #[pyo3(text_signature = "($self, /)")]
    /// HV.cli_type() -> ObjectClassifier
    ///
    /// Return a classifier that classifies by type.
    ///
    /// The classification of each object is the type, as given by its
    /// C-level member 'ob_type'. (This is the same as the type returned
    /// by the Python-level builtin 'type'.)
    fn cli_type<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, ObjectClassifier>> {
        crate::classifier::simple::new_type(slf)
    }

    #[pyo3(signature = (cond_cli, cond_kind, classify, memoized_kind), text_signature = None)]
    #[allow(clippy::empty_docs)] // as the C docstring
    // The exact C docstring (empty); `///` would not preserve it.
    #[doc = "\n"]
    fn cli_user_defined<'py>(
        slf: &Bound<'py, Self>,
        cond_cli: &Bound<'py, ObjectClassifier>,
        cond_kind: &Bound<'py, PyAny>,
        classify: &Bound<'py, PyAny>,
        memoized_kind: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, ObjectClassifier>> {
        crate::classifier::user::new(slf.py(), cond_cli, cond_kind, classify, memoized_kind)
    }

    // ---- types ----

    #[pyo3(signature = (weakref, /), text_signature = "($self, object, /)")]
    /// HV.delete_extra_type(weakref)
    ///
    /// Delete extra type information. For internal use as a weak-ref callback.
    fn delete_extra_type(&self, weakref: &Bound<'_, PyAny>) -> PyResult<()> {
        let py = weakref.py();
        // SAFETY: type checks of a live object.
        if unsafe { py::PyWeakref_CheckRef(weakref.as_ptr()) == 0 && py::PyWeakref_CheckProxy(weakref.as_ptr()) == 0 } {
            let name = weakref.get_type().name().map(|n| n.to_string()).unwrap_or_default();
            return Err(PyTypeError::new_err(format!("delete_extra_type: argument must be a weak ref, got '{name:.50}'")));
        }
        let removed = {
            let mut table = self.table.borrow_mut(py);
            let key = table.iter().find(|(_, e)| e.weak.is(weakref)).map(|(&k, _)| k);
            key.and_then(|k| table.remove(&k))
        };
        match removed {
            Some(entry) => {
                drop(entry); // after the borrow: releases the weak reference
                Ok(())
            }
            None => Err(PyValueError::new_err(format!("delete_extra_type: reference object {:p} not found", weakref.as_ptr()))),
        }
    }

    #[pyo3(name = "register__hiding_tag__type", signature = (r#type), text_signature = None)]
    /// HV.register__hiding_tag__type(type)
    ///
    /// Register a type of objects that may be hidden from the heap view
    /// defined by HV. The type must have a slot named _hiding_tag_. An object
    /// that is an instance of the type, or of a subtype, is hidden when its
    /// _hiding_tag_ is HV._hiding_tag_.
    fn register_hiding_tag_type(slf: &Bound<'_, Self>, r#type: &Bound<'_, PyType>) -> PyResult<()> {
        let t = r#type.as_type_ptr();
        let offs = member_offset(r#type, "_hiding_tag_")
            .ok_or_else(|| PyValueError::new_err("register__hiding_tag__type: type has no '_hiding_tag_' slot"))?;
        if Self::xt(slf, t)?.hiding != Hiding::Visible {
            return Err(PyValueError::new_err("register__hiding_tag__type: type is already registered"));
        }
        Self::modify_xt(slf, t, |xt| xt.hiding = Hiding::Tag(offs));
        Ok(())
    }

    #[pyo3(signature = (r#type), text_signature = None)]
    /// HV.register_hidden_exact_type(type)
    ///
    /// Register a type of objects that should be hidden from the heap view
    /// defined by HV. Objects of the exact type registered -- not including
    /// subtypes -- will be hidden.
    ///
    /// See also: register__hiding_tag__type.
    fn register_hidden_exact_type(slf: &Bound<'_, Self>, r#type: &Bound<'_, PyType>) -> PyResult<()> {
        let t = r#type.as_type_ptr();
        if Self::xt(slf, t)?.hiding != Hiding::Visible {
            return Err(PyValueError::new_err("register_hidden_exact_type: type is already registered"));
        }
        Self::modify_xt(slf, t, |xt| xt.hiding = Hiding::Hidden);
        Ok(())
    }

    // ---- sizes and relations ----

    #[pyo3(name = "heap", text_signature = "($self, /)")]
    /// HV.heap() -> NodeSet
    ///
    /// Return a set containing all 'visible objects' in the heap view
    /// defined by HV. See also HeapView.__doc__.
    fn py_heap<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        Ok(Self::heap(slf)?.into_any())
    }

    #[pyo3(signature = (object, /), text_signature = "($self, object, /)")]
    /// HV.indisize_sum(S:iterable) -> int
    ///
    /// Return the sum of the 'individual size' of the objects in S.
    /// See also HeapView.__doc.
    fn indisize_sum(slf: &Bound<'_, Self>, object: &Bound<'_, PyAny>) -> PyResult<isize> {
        let mat = materialize(object)?;
        let mut sum: isize = 0;
        for_each_item(&mat, |obj| {
            sum = sum.wrapping_add(Self::size(slf, &obj)? as isize);
            CONTINUE
        })?;
        Ok(sum)
    }

    #[pyo3(signature = (src, tgt, /), text_signature = None)]
    /// HV.numedges(src, tgt) -> int
    ///
    /// Return the number of edges from src to tgt.
    fn numedges(slf: &Bound<'_, Self>, src: &Bound<'_, PyAny>, tgt: &Bound<'_, PyAny>) -> PyResult<isize> {
        let mut n = 0;
        Self::traverse(slf, src, |obj| {
            if obj.is(tgt) {
                n += 1;
            }
            CONTINUE
        })?;
        Ok(n)
    }

    #[pyo3(signature = (src, tgt), text_signature = None)]
    /// HV.relate(src, tgt) -> relation structure
    ///
    /// Return a description of the relation between src and tgt. This is used
    /// for descriptions of edges in paths.
    ///
    /// [The result is in a special format that I choose to not define here
    /// since it is for special low-level use and subject to change.]
    fn relate<'py>(slf: &Bound<'py, Self>, src: &Bound<'py, PyAny>, tgt: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyTuple>> {
        let py = slf.py();
        let mut v = RelateVisit {
            hr: NyHeapRelate { flags: 0, hv: slf.as_ptr(), src: src.as_ptr(), tgt: tgt.as_ptr(), visit: Some(relate_visit) },
            py,
            relas: Default::default(),
            error: None,
        };
        // SAFETY: a NyHeapRelate for this view and live objects.
        let r = unsafe { Self::std_relate(&mut v.hr) };
        if let Some(e) = v.error.take() {
            return Err(e);
        }
        if r == -1 {
            return Err(PyErr::fetch(py));
        }
        PyTuple::new(py, v.relas.into_iter().map(|l| PyTuple::new(py, l)).collect::<PyResult<Vec<_>>>()?)
    }

    #[pyo3(signature = (object, /), text_signature = "($self, object, /)")]
    /// HV.relimg(S:iterable) -> NodeSet
    ///
    /// Return the 'relational image of HV wrt S'. That is, the set of nodes
    /// that are directly referred to from the nodes in S via the visible heap
    /// reachability relation as defined by HV.
    fn relimg<'py>(slf: &Bound<'py, Self>, object: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let mat = materialize(object)?;
        let hs = slf.get().new_nodeset(py)?;
        for_each_item(&mat, |obj| {
            Self::traverse(slf, &obj, insert_into(&hs))?;
            CONTINUE
        })?;
        Self::remove_hidden(slf, &hs)?;
        Ok(hs.into_any())
    }

    // ---- reachability and paths ----

    #[pyo3(signature = (start, avoid), text_signature = None)]
    /// HV.reachable(X:NodeSet, Y:NodeSet) -> NodeSet
    ///
    /// Return the set of objects reached via a path in the visible heap as
    /// defined by HV, from some object in X, avoiding any object in Y.
    fn reachable<'py>(slf: &Bound<'py, Self>, start: &Bound<'py, PyAny>, avoid: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        Self::reach(slf, start, avoid, false)
    }

    #[pyo3(signature = (start, avoid), text_signature = None)]
    /// HV.reachable_x(X:NodeSet, Y:NodeSet) -> NodeSet
    ///
    /// Return the set of objects reached via a path in the visible heap as
    /// defined by HV, from some object in X, avoiding any object in Y except
    /// at the end of the path.
    fn reachable_x<'py>(slf: &Bound<'py, Self>, start: &Bound<'py, PyAny>, avoid: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        Self::reach(slf, start, avoid, true)
    }

    #[pyo3(signature = (G, U, S, AvoidEdges = None, find_one = 0), text_signature = None)]
    /// HV.shpathstep(G:NodeGraph, U:NodeSet, S:NodeSet
    ///               [,AvoidEdges:NodeGraph [,find_one:bool]]) -> NodeSet
    ///
    /// This method implements one step of a shortest path algorithm.
    /// The arguments are:
    ///
    ///     G           Updated by the method, with the edges from nodes in the
    ///                 source set to the new nodes visited.
    ///     U           The source set for this step.
    ///     S           The set of already visited nodes.
    ///     AvoidEdges  Edges to avoid.
    ///     find_one    If True, at most one edge will be found from each node
    ///                 in the source set. Normally, all edges will be found.
    ///
    /// Return value:   The new nodes visited. This may be used for the
    ///                 U argument the next time the method is called.
    ///
    /// See also: shpgraph_algorithm in Path.py.
    #[allow(non_snake_case)]
    fn shpathstep<'py>(
        slf: &Bound<'py, Self>,
        G: &Bound<'py, NodeGraph>,
        U: &Bound<'py, PyAny>,
        S: &Bound<'py, PyAny>,
        AvoidEdges: Option<&Bound<'py, NodeGraph>>,
        find_one: c_int,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let (u_set, s_set) = (nodeset_arg(U)?, nodeset_arg(S)?);
        let avoid = AvoidEdges.filter(|a| a.as_any().len().map_or(true, |n| n != 0));
        let v_set = slf.get().new_nodeset(py)?;
        let own: [*mut PyObject; 6] = [
            slf.as_ptr(),
            s_set.as_any().as_ptr(),
            v_set.as_any().as_ptr(),
            G.as_ptr(),
            avoid.map_or(std::ptr::null_mut(), |a| a.as_ptr()),
            u_set.as_any().as_ptr(),
        ];
        u_set.for_each(|u| {
            if own.contains(&u.as_ptr()) {
                return CONTINUE;
            }
            let u = u.to_owned();
            Self::traverse(slf, &u, |v| {
                if let Some(a) = avoid {
                    if a.get().targets(py, &u).iter().any(|t| t.is(&*v)) {
                        return CONTINUE;
                    }
                }
                if s_set.contains(&v)? {
                    return CONTINUE;
                }
                let already = v_set.insert(&v)?;
                if !already || find_one == 0 {
                    G.get().add_edge(py, &v, &u);
                }
                CONTINUE
            })?;
            CONTINUE
        })?;
        Ok(v_set.into_any())
    }

    // ---- referrer and owner graphs ----

    #[pyo3(signature = (owners, /), text_signature = None)]
    /// HV.update_dictowners(owners:NodeGraph)
    ///
    /// Update owners with ownership edges.
    ///
    /// The dict owners graph will be updated with an edge from each dict
    /// object in the heap, to either its owner or to None.
    fn update_dictowners(slf: &Bound<'_, Self>, owners: &Bound<'_, NodeGraph>) -> PyResult<()> {
        crate::classifier::dictof::dictof_update(slf, owners.get())
    }

    #[pyo3(signature = (X, Y, /), text_signature = None)]
    /// HV.update_referrers(X:NodeGraph, Y:NodeSet)
    ///
    /// Update referrer graph X for Y.
    ///
    /// The visible heap defined by HV will be traversed from the root of HV
    /// so that the edges of every path from the root to nodes in Y will be
    /// represented, inverted, in X.
    #[allow(non_snake_case)]
    fn update_referrers(slf: &Bound<'_, Self>, X: &Bound<'_, NodeGraph>, Y: &Bound<'_, PyAny>) -> PyResult<()> {
        Self::referrers_of(slf, X, &nodeset_arg(Y)?)
    }

    #[pyo3(signature = (X, /), text_signature = None)]
    /// HV.update_referrers_completely(X:nodegraph)
    ///
    /// Update referrer graph X 'completely'.
    ///
    /// [Experimental algorithm that updates X with the referrers to all
    /// objects in the heap (of visible nodes as defined in HV). It is not
    /// normally used.]
    #[allow(non_snake_case)]
    fn update_referrers_completely(slf: &Bound<'_, Self>, X: &Bound<'_, NodeGraph>) -> PyResult<()> {
        let py = slf.py();
        let objects = py.import("gc")?.call_method0("get_objects")?.cast_into::<PyList>()?;
        let rg = X.get();
        rg.clear_edges(py);
        // Hide nothing while walking (the tag is restored below).
        let hiding_tag = slf.get().hiding_tag.replace(py, Some(py.None()));
        let tag_ptr = hiding_tag.as_ref().map_or(std::ptr::null_mut(), |t| t.as_ptr());
        let none = py.None().into_bound(py);
        let r = (|| {
            for retainer in objects.iter() {
                if retainer.is(X) || retainer.is_instance_of::<NodeGraph>() {
                    continue; // Note 22/11 2004
                }
                // SAFETY: reading the hiding tag of a live node set.
                let hidden_set = is_nodeset(&retainer) && unsafe { (*retainer.as_ptr().cast::<NyNodeSetObject>())._hiding_tag_ } == tag_ptr;
                let ret = if hidden_set { &none } else { &retainer };
                Self::traverse(slf, &retainer, |obj| {
                    if !Self::is_obj_hidden(slf, obj.as_ptr())? {
                        rg.add_edge(py, &obj, ret);
                    }
                    CONTINUE
                })?;
            }
            Ok(())
        })();
        drop(slf.get().hiding_tag.replace(py, hiding_tag));
        r
    }

    // ---- GC ----

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        // SAFETY: tp_traverse runs with the GIL held.
        let py = unsafe { Python::assume_attached() };
        let mut ptrs = vec![self.static_types.as_ptr()];
        for cell in [&self.root, &self.limitframe, &self.hiding_tag, &self.weak_type_callback] {
            if let Some(o) = cell.try_borrow(py) {
                ptrs.push(crate::gil::opt_ptr(&o));
            }
        }
        if let Some(table) = self.table.try_borrow(py) {
            ptrs.extend(table.values().map(|e| e.weak.as_ptr()));
        }
        crate::gil::visit_ptrs(&visit, ptrs)
    }

    fn __clear__(&self) {
        // SAFETY: tp_clear runs with the GIL held.
        let py = unsafe { Python::assume_attached() };
        let table = std::mem::take(&mut *self.table.borrow_mut(py));
        let old = [
            self.root.replace(py, None),
            self.limitframe.replace(py, None),
            self.hiding_tag.replace(py, None),
            self.weak_type_callback.replace(py, None),
        ];
        drop(table);
        drop(old);
    }
}

/// `obj` as a node set, or a TypeError.
fn nodeset_arg<'py>(obj: &Bound<'py, PyAny>) -> PyResult<NodeSet<'py>> {
    NodeSet::of(obj).ok_or_else(|| {
        let name = obj.get_type().name().map(|n| n.to_string()).unwrap_or_default();
        PyTypeError::new_err(format!("argument must be guppy.sets.setsc.NodeSet, not {name}"))
    })
}

/// Offset of the object member `name` in `type_` or its bases.
fn member_offset(type_: &Bound<'_, PyType>, name: &str) -> Option<isize> {
    let want = std::ffi::CString::new(name).ok()?;
    for t in type_.mro().iter() {
        let Ok(t) = t.cast::<PyType>() else { continue };
        // SAFETY: tp_members of a live type is NULL or a NULL-name-terminated array.
        unsafe {
            let mut mp = (*t.as_type_ptr()).tp_members;
            if mp.is_null() {
                continue;
            }
            while !(*mp).name.is_null() {
                if CStr::from_ptr((*mp).name) == want.as_c_str() {
                    return Some((*mp).offset);
                }
                mp = mp.add(1);
            }
        }
    }
    None
}

impl HeapView {
    fn reach<'py>(
        slf: &Bound<'py, Self>,
        start: &Bound<'py, PyAny>,
        avoid: &Bound<'py, PyAny>,
        include_avoided: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let (start, avoid) = (nodeset_arg(start)?, nodeset_arg(avoid)?);
        let visited = slf.get().new_nodeset(py)?;
        let mut stack: Vec<Bound<'py, PyAny>> = Vec::new();
        let rec = |obj: Borrowed<'_, 'py, PyAny>, stack: &mut Vec<Bound<'py, PyAny>>| -> Flow {
            if include_avoided {
                // reachable_x: avoided objects are included, just not
                // traversed further.
                if !visited.insert(&obj)? && !avoid.contains(&obj)? {
                    stack.push(obj.to_owned());
                }
            } else if !avoid.contains(&obj)? && !visited.insert(&obj)? {
                stack.push(obj.to_owned());
            }
            CONTINUE
        };
        start.for_each(|obj| rec(obj, &mut stack))?;
        while let Some(obj) = stack.pop() {
            Self::traverse(slf, &obj, |child| rec(child, &mut stack))?;
        }
        Self::remove_hidden(slf, &visited)?;
        Ok(visited.into_any())
    }

    /// Add to `rg` the inverted edges of every path from the root to a node
    /// in `targets`.
    fn referrers_of(slf: &Bound<'_, Self>, rg: &Bound<'_, NodeGraph>, targets: &NodeSet<'_>) -> PyResult<()> {
        let py = slf.py();
        // SAFETY: a refcount query on a live object.
        let unique = |o: &Bound<'_, PyAny>| unsafe { PyUnstable_Object_IsUniquelyReferenced(o.as_ptr()) } != 0;
        let (markset, outset, trace_set) = (NodeSet::new(py)?, NodeSet::new(py)?, NodeSet::new(py)?);
        let root = slf.get().root.get_ref(py).map(|r| r.into_bound(py));
        let mut to_visit: Vec<Step<'_>> = Vec::new();
        let mut trace: Vec<(Bound<'_, PyAny>, bool)> = Vec::new();
        if let Some(r) = &root {
            to_visit.push(Step::Enter(r.clone()));
        }
        while let Some(step) = to_visit.pop() {
            match step {
                Step::Leave => {
                    let (last_obj, last_res) = trace.pop().expect("a Leave per Enter");
                    trace_set.remove(&last_obj)?;
                    if last_res {
                        if !unique(&last_obj) {
                            outset.insert(&last_obj)?;
                        }
                        if let Some((last_last, res)) = trace.last_mut() {
                            rg.get().add_edge(py, &last_obj, last_last);
                            *res = true;
                        }
                    } else if !unique(&last_obj) {
                        markset.insert(&last_obj)?;
                    }
                }
                Step::Enter(obj) => {
                    let xt = Self::xt(slf, ob_type(obj.as_ptr()))?;
                    let mut is_target = None;
                    if xt.traverses_nothing() {
                        let t = targets.contains(&obj)?;
                        if !t {
                            continue;
                        }
                        is_target = Some(t);
                    }
                    if markset.contains(&obj)? {
                        continue;
                    }
                    let no_recurse = trace_set.insert(&obj)? || outset.contains(&obj)?;
                    let do_trace = no_recurse
                        || match is_target {
                            Some(t) => t,
                            None => targets.contains(&obj)?,
                        };
                    trace.push((obj.clone(), do_trace));
                    to_visit.push(Step::Leave);
                    if !no_recurse {
                        let skip = [rg.as_ptr(), root.as_ref().map_or(std::ptr::null_mut(), |r| r.as_ptr())];
                        let r = with_visitor(
                            py,
                            |child| {
                                if !skip.contains(&child.as_ptr()) {
                                    to_visit.push(Step::Enter(child.to_owned()));
                                }
                                CONTINUE
                            },
                            // SAFETY: a live object and with_visitor's visitproc pair.
                            |visit, arg| unsafe { Self::xt_traverse_raw(slf, &xt, obj.as_ptr(), visit, arg) },
                        );
                        r?;
                    }
                }
            }
        }
        Ok(())
    }
}
