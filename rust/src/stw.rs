//! Stop-the-world section and the stack-allocated work lists / node sets
//! that heap traversals use (src/heapy/stoptheworld.h, worklist.h,
//! impsets.c). Each wrapper releases its resource on drop, so error paths
//! need no cleanup code. Declare the `StopWorld` guard first: locals drop in
//! reverse order, and the C helpers assert the world is still stopped when
//! the lists are destroyed.

use std::ffi::c_int;
use std::mem::zeroed;

use pyo3_ffi::PyObject;

use crate::ffi::*;

/// NY_STOP_WORLD() ... NY_START_WORLD(). A no-op on the GIL build except for
/// the debug-build bookkeeping the C asserts check.
pub struct StopWorld(());

impl StopWorld {
    pub unsafe fn new() -> Self {
        NyStopWorld();
        StopWorld(())
    }
}

impl Drop for StopWorld {
    fn drop(&mut self) {
        unsafe { NyStartWorld() };
    }
}

/// NySTWWorkList on the stack.
pub struct WorkList(NySTWWorkList);

impl WorkList {
    /// Zeroed; safe to drop even if `init` is never called or fails.
    pub fn new() -> Self {
        WorkList(unsafe { zeroed() })
    }
    pub unsafe fn init(&mut self, ms: *mut HeapycState) -> c_int {
        NySTWWorkList_InitOnStack(ms, &mut self.0)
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
        unsafe { NySTWWorkList_Destroy(&mut self.0) };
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
