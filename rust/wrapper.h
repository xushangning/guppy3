/* Input to bindgen: the C ABI heapyc shares with others. The guppy headers
   (unmodified upstream) give the heap definitions exchanged with setsc and
   other extensions, and setsc's node-set exports; the CPython internal
   headers give the interpreter structures heapy reads. */
#define PY_SSIZE_T_CLEAN
#include <Python.h>

#include "../src/heapy/heapdef.h"
#include "../src/heapy/stdtypes.h"
#include "../src/sets/nodeset.h"

#define Py_BUILD_CORE 1
#include <internal/pycore_interp_structs.h>
#include <internal/pycore_interp.h>
#include <internal/pycore_runtime.h>
#include <internal/pycore_pystate.h>
#include <internal/pycore_frame.h>
#include <internal/pycore_interpframe_structs.h>
#include <internal/pycore_stackref.h>
#include <internal/pycore_code.h>
#include <internal/pycore_gc.h>
#include <internal/pycore_object.h>
#include <internal/pycore_sysmodule.h>
#include <internal/pycore_typeobject.h>
#include <internal/pycore_setobject.h>
#include <internal/pycore_tracemalloc.h>
#undef Py_BUILD_CORE
