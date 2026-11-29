/* Input to bindgen: everything Rust needs to see from CPython and from the
   C parts of heapyc that are not yet ported. The order mirrors the C files:
   public API and guppy headers first, then CPython internals. */
#define PY_SSIZE_T_CLEAN
#include <Python.h>

#include "../src/include/guppy.h"
#include "../src/include/pythoncapi_compat.h"

#include "../src/heapy/impsets.h"
#include "../src/heapy/heapdef.h"
#include "../src/heapy/heapy.h"
#include "../src/heapy/classifier.h"
#include "../src/heapy/hv.h"
#include "../src/heapy/nodegraph.h"
#include "../src/heapy/relation.h"
#include "../src/heapy/rootstate.h"
#include "../src/heapy/stdtypes.h"
#include "../src/heapy/stdtypes_internal.h"
#include "../src/heapy/utils.h"
#include "../src/heapy/stoptheworld.h"
#include "../src/heapy/worklist.h"
#include "../src/heapy/xmemstats.h"
#include "../src/heapy/port.h"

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
