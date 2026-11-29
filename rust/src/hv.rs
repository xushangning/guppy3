//! HeapView methods (from src/heapy/hv.c).

use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};

use pyo3_ffi as py;
use pyo3_ffi::{PyObject, PyTypeObject};

use crate::ffi::*;
use crate::guard::ffi_guard;

type Traverse = unsafe extern "C" fn(*mut ExtraType, *mut PyObject, visitproc, *mut c_void) -> c_int;
type MethodKw =
    unsafe extern "C" fn(*mut NyHeapViewObject, *mut PyObject, *mut PyObject) -> *mut PyObject;

/// `HeapView(root, heapdefs:tuple)`: tp_new of HeapView.
#[no_mangle]
pub unsafe extern "C" fn hv_new(
    type_: *mut PyTypeObject,
    args: *mut PyObject,
    kwds: *mut PyObject,
) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let mut root: *mut PyObject = null_mut();
        let mut heapdefs: *mut PyObject = null_mut();
        let kwlist = [c"root".as_ptr(), c"heapdefs".as_ptr(), null()];
        if py::PyArg_ParseTupleAndKeywords(
            args,
            kwds,
            c"OO!:hv_new".as_ptr(),
            kwlist.as_ptr(),
            &mut root as *mut *mut PyObject,
            &raw mut py::PyTuple_Type,
            &mut heapdefs as *mut *mut PyObject,
        ) == 0
        {
            return null_mut();
        }
        NyHeapView_SubTypeNew(type_, root, heapdefs.cast())
    })
}
check_sig!(hv_new: unsafe extern "C" fn(*mut PyTypeObject, *mut PyObject, *mut PyObject) -> *mut PyObject);

/// Parse the single `type` argument shared by the two register methods.
unsafe fn parse_type_arg(args: *mut PyObject, kwds: *mut PyObject) -> Option<*mut PyTypeObject> {
    let mut type_: *mut PyTypeObject = null_mut();
    let kwlist = [c"type".as_ptr(), null()];
    let ok = py::PyArg_ParseTupleAndKeywords(
        args,
        kwds,
        c"O!:register_hiding_type".as_ptr(),
        kwlist.as_ptr(),
        &raw mut py::PyType_Type,
        &mut type_ as *mut *mut PyTypeObject,
    );
    (ok != 0).then_some(type_)
}

/// Look up (or create) the ExtraType of `type_`, failing if it already has a
/// hiding registration. Returns None with an exception set on failure.
/// (Ny_BEGIN_CRITICAL_SECTION is a no-op on the GIL build.)
unsafe fn unregistered_extra_type(
    hv: *mut NyHeapViewObject,
    type_: *mut PyTypeObject,
    already_msg: &std::ffi::CStr,
) -> Option<*mut ExtraType> {
    let xt = hv_extra_type(hv, type_);
    if xt == &raw mut xt_error {
        return None;
    }
    let code = (*xt).xt_trav_code as u32;
    if code == XT_HE || code == XT_HI {
        py::PyErr_SetString(py::PyExc_ValueError, already_msg.as_ptr());
        return None;
    }
    Some(xt)
}

/// `HV.register__hiding_tag__type(type)`
#[no_mangle]
pub unsafe extern "C" fn hv_register__hiding_tag__type(
    hv: *mut NyHeapViewObject,
    args: *mut PyObject,
    kwds: *mut PyObject,
) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let Some(type_) = parse_type_arg(args, kwds) else {
            return null_mut();
        };
        let offs = hv_get_member_offset(type_, c"_hiding_tag_".as_ptr() as *mut c_char);
        if offs == -1 {
            py::PyErr_SetString(
                py::PyExc_ValueError,
                c"register__hiding_tag__type: type has no '_hiding_tag_' slot".as_ptr(),
            );
            return null_mut();
        }
        let Some(xt) = unregistered_extra_type(
            hv,
            type_,
            c"register__hiding_tag__type: type is already registered",
        ) else {
            return null_mut();
        };
        (*xt).xt_he_traverse = (*xt).xt_traverse;
        (*xt).xt_he_xt = xt;
        (*xt).xt_he_offs = offs;
        (*xt).xt_traverse = Some(xt_he_traverse);
        (*xt).xt_trav_code = XT_HE as c_int;
        py::Py_NewRef(py::Py_None())
    })
}
check_sig!(hv_register__hiding_tag__type: MethodKw);

/// `HV.register_hidden_exact_type(type)`
#[no_mangle]
pub unsafe extern "C" fn hv_register_hidden_exact_type(
    hv: *mut NyHeapViewObject,
    args: *mut PyObject,
    kwds: *mut PyObject,
) -> *mut PyObject {
    ffi_guard(|| unsafe {
        let Some(type_) = parse_type_arg(args, kwds) else {
            return null_mut();
        };
        let Some(xt) = unregistered_extra_type(
            hv,
            type_,
            c"register_hidden_exact_type: type is already registered",
        ) else {
            return null_mut();
        };
        (*xt).xt_traverse = Some(xt_no_traverse);
        (*xt).xt_trav_code = XT_HI as c_int;
        py::Py_NewRef(py::Py_None())
    })
}
check_sig!(hv_register_hidden_exact_type: MethodKw);

/// Traversal for types registered with register_hidden_exact_type: visit nothing.
#[no_mangle]
pub unsafe extern "C" fn xt_no_traverse(
    _xt: *mut ExtraType,
    _obj: *mut PyObject,
    _visit: visitproc,
    _arg: *mut c_void,
) -> c_int {
    0
}
check_sig!(xt_no_traverse: Traverse);

/// Traversal for types with a `_hiding_tag_` slot: skip the object if its tag
/// is the view's hiding tag, else use the type's own traversal.
#[no_mangle]
pub unsafe extern "C" fn xt_he_traverse(
    xt: *mut ExtraType,
    obj: *mut PyObject,
    visit: visitproc,
    arg: *mut c_void,
) -> c_int {
    ffi_guard(|| unsafe {
        let hv = (*xt).xt_hv;
        let phe = obj.cast::<u8>().offset((*xt).xt_he_offs).cast::<*mut PyObject>();
        if *phe == (*hv)._hiding_tag_ {
            return 0;
        }
        let inner = (*xt).xt_he_traverse.expect("xt_he_traverse is NULL");
        inner(xt, obj, visit, arg)
    })
}
check_sig!(xt_he_traverse: Traverse);
