//! Stop-the-world section and the stack-allocated work lists / node sets
//! that heap traversals use (src/heapy/stoptheworld.h, worklist.h,
//! impsets.c). Each wrapper releases its resource on drop, so error paths
//! need no cleanup code. Declare the `StopWorld` guard first: locals drop in
//! reverse order, and the C helpers assert the world is still stopped when
//! the lists are destroyed.

use std::ffi::c_int;
use std::mem::{size_of, zeroed};

use pyo3_ffi::PyObject;

use crate::ffi::*;

/// Whether this thread has "stopped the world" (stoptheworld.h). On the GIL
/// build the world never actually stops; the flag exists for the debug
/// assertions of the C reference code, which reads it under this name.
#[cfg_attr(ported = "_world_stopped", no_mangle)]
#[thread_local]
pub static mut _world_stopped: c_int = 0;

/// NY_STOP_WORLD() ... NY_START_WORLD() for the GIL build.
pub struct StopWorld(());

impl StopWorld {
    pub unsafe fn new() -> Self {
        debug_assert!(_world_stopped == 0, "world already stopped");
        _world_stopped = 1;
        StopWorld(())
    }
}

impl Drop for StopWorld {
    fn drop(&mut self) {
        unsafe { _world_stopped = 0 };
    }
}

/// NySTWWorkList on the stack.
pub struct WorkList(NySTWWorkList);

impl WorkList {
    /// Zeroed; safe to drop even if `init` is never called or fails.
    pub fn new() -> Self {
        WorkList(unsafe { zeroed() })
    }
    /// NySTWWorkList_InitOnStack: an empty list whose keepalive node set
    /// holds what is pushed (the GIL build may run signal handlers mid-walk).
    pub unsafe fn init(&mut self, ms: *mut HeapycState) -> c_int {
        self.0.allo_size = 0;
        self.0.used_size = 0;
        self.0.arr = std::ptr::null_mut();
        NySTWMutNodeSet_InitOnStack((*(*ms).nodeset_exports).ms, &mut self.0.keepalive)
    }
    pub fn len(&self) -> isize {
        self.0.used_size
    }
    pub unsafe fn push(&mut self, obj: *mut PyObject) -> c_int {
        NySTWWorkList_Push(&mut self.0, obj)
    }
    /// Borrowed reference, or NULL with an exception set.
    pub unsafe fn pop(&mut self) -> *mut PyObject {
        NySTWWorkList_Pop(&mut self.0)
    }
    pub unsafe fn peek(&mut self) -> *mut PyObject {
        NySTWWorkList_Peek(&mut self.0)
    }
    pub unsafe fn replace_last(&mut self, obj: *mut PyObject) -> c_int {
        NySTWWorkList_ReplaceLast(&mut self.0, obj)
    }
}

impl Drop for WorkList {
    fn drop(&mut self) {
        // NySTWWorkList_Destroy
        unsafe {
            py::PyMem_Free(self.0.arr.cast());
            self.0.arr = std::ptr::null_mut();
            self.0.allo_size = 0;
            self.0.used_size = 0;
            NySTWMutNodeSet_Destroy(&mut self.0.keepalive);
        }
    }
}

/// A stop-the-world mutable node set on the stack (NySTWMutNodeSet_*).
pub struct StackNodeSet(NyNodeSetObject);

impl StackNodeSet {
    pub fn new() -> Self {
        StackNodeSet(unsafe { zeroed() })
    }
    pub unsafe fn init(&mut self, ms: *mut HeapycState) -> c_int {
        NySTWMutNodeSet_InitOnStack((*(*ms).nodeset_exports).ms, &mut self.0)
    }
    pub fn as_ptr(&mut self) -> *mut NyNodeSetObject {
        &mut self.0
    }
}

impl Drop for StackNodeSet {
    fn drop(&mut self) {
        unsafe { NySTWMutNodeSet_Destroy(&mut self.0) };
    }
}

// ---------------------------------------------------------------------------
// NySTWWorkList operations (from src/heapy/worklist.c). The list holds
// borrowed references; on the GIL build its keepalive node set keeps the
// objects alive while the traversal may be interrupted by a signal.
// ---------------------------------------------------------------------------

use crate::guard::ffi_guard;
use pyo3_ffi as py;

/// roundupsize (roundupsize.h): mild over-allocation for amortized growth.
fn roundupsize(n: isize) -> isize {
    let mut nbits = 0;
    let mut n2 = (n as usize) >> 5;
    loop {
        n2 >>= 3;
        nbits += 3;
        if n2 == 0 {
            break;
        }
    }
    ((n >> nbits) + 1) << nbits
}

unsafe fn index_error(msg: &std::ffi::CStr) {
    py::PyErr_SetString(py::PyExc_IndexError, msg.as_ptr());
}

#[cfg_attr(ported = "NySTWWorkList_Push", no_mangle)]
pub unsafe extern "C" fn NySTWWorkList_Push(w: *mut NySTWWorkList, ob: *mut PyObject) -> c_int {
    ffi_guard(|| unsafe {
        let w = &mut *w;
        if NyNodeSet_setobj(&mut w.keepalive, ob) == -1 {
            return -1;
        }
        if w.allo_size == w.used_size {
            let allo = roundupsize(w.allo_size + 1);
            let arr = py::PyMem_Realloc(w.arr.cast(), allo as usize * size_of::<*mut PyObject>());
            if arr.is_null() {
                py::PyErr_NoMemory();
                return -1;
            }
            w.arr = arr.cast();
            w.allo_size = allo;
        }
        *w.arr.offset(w.used_size) = ob;
        w.used_size += 1;
        0
    })
}
check_sig!(NySTWWorkList_Push: unsafe extern "C" fn(*mut NySTWWorkList, *mut PyObject) -> c_int);

#[cfg_attr(ported = "NySTWWorkList_Pop", no_mangle)]
pub unsafe extern "C" fn NySTWWorkList_Pop(w: *mut NySTWWorkList) -> *mut PyObject {
    let w = &mut *w;
    if w.used_size == 0 {
        index_error(c"pop from empty list");
        return std::ptr::null_mut();
    }
    w.used_size -= 1;
    *w.arr.offset(w.used_size)
}
check_sig!(NySTWWorkList_Pop: unsafe extern "C" fn(*mut NySTWWorkList) -> *mut PyObject);

#[cfg_attr(ported = "NySTWWorkList_Peek", no_mangle)]
pub unsafe extern "C" fn NySTWWorkList_Peek(w: *mut NySTWWorkList) -> *mut PyObject {
    let w = &*w;
    if w.used_size == 0 {
        index_error(c"peek in empty list");
        return std::ptr::null_mut();
    }
    *w.arr.offset(w.used_size - 1)
}
check_sig!(NySTWWorkList_Peek: unsafe extern "C" fn(*mut NySTWWorkList) -> *mut PyObject);

#[cfg_attr(ported = "NySTWWorkList_ReplaceLast", no_mangle)]
pub unsafe extern "C" fn NySTWWorkList_ReplaceLast(w: *mut NySTWWorkList, ob: *mut PyObject) -> c_int {
    let w = &mut *w;
    if w.used_size == 0 {
        index_error(c"replace last in empty list");
        return -1;
    }
    if NyNodeSet_setobj(&mut w.keepalive, ob) == -1 {
        return -1;
    }
    *w.arr.offset(w.used_size - 1) = ob;
    0
}
check_sig!(NySTWWorkList_ReplaceLast: unsafe extern "C" fn(*mut NySTWWorkList, *mut PyObject) -> c_int);
