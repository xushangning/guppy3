#define PY_SSIZE_T_CLEAN
#include <Python.h>

#include "../include/guppy.h"
#include "../include/pythoncapi_compat.h"

#include "impsets.h"
#include "roundupsize.h"
#include "worklist.h"

/* NySTWWorkList_Push: ported to Rust (rust/src/stw.rs). While NY_RUST_NySTWWorkList_Push is defined
   (PORTED in rust/build.rs) this C version is compiled as NySTWWorkList_Push_c. */
#ifdef NY_RUST_NySTWWorkList_Push
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
int
NY_C_NAME(NySTWWorkList_Push)(NySTWWorkList *w, PyObject *ob)
{
#ifndef Py_GIL_DISABLED
    if (NyNodeSet_setobj(&w->keepalive, ob) == -1)
        return -1;
#endif

    if (w->allo_size == w->used_size) {
        Py_ssize_t allo = roundupsize(w->allo_size + 1);
        PyObject **arr = w->arr;

        PyMem_Resize(arr, PyObject *, allo);
        if (!arr) {
            PyErr_NoMemory();
            return -1;
        }

        w->arr = arr;
        w->allo_size = allo;
    }

    w->arr[w->used_size++] = ob;
    return 0;
}
#undef NY_C_NAME

/* NySTWWorkList_Pop: ported to Rust (rust/src/stw.rs). While NY_RUST_NySTWWorkList_Pop is defined
   (PORTED in rust/build.rs) this C version is compiled as NySTWWorkList_Pop_c. */
#ifdef NY_RUST_NySTWWorkList_Pop
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
PyObject *
NY_C_NAME(NySTWWorkList_Pop)(NySTWWorkList *w)
{
    if (!w->used_size) {
        PyErr_SetString(PyExc_IndexError, "pop from empty list");
        return NULL;
    }
    return w->arr[--w->used_size];
}
#undef NY_C_NAME

/* NySTWWorkList_Peek: ported to Rust (rust/src/stw.rs). While NY_RUST_NySTWWorkList_Peek is defined
   (PORTED in rust/build.rs) this C version is compiled as NySTWWorkList_Peek_c. */
#ifdef NY_RUST_NySTWWorkList_Peek
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
PyObject *
NY_C_NAME(NySTWWorkList_Peek)(NySTWWorkList *w)
{
    if (!w->used_size) {
        PyErr_SetString(PyExc_IndexError, "peek in empty list");
        return NULL;
    }
    return w->arr[w->used_size - 1];
}
#undef NY_C_NAME

/* NySTWWorkList_ReplaceLast: ported to Rust (rust/src/stw.rs). While NY_RUST_NySTWWorkList_ReplaceLast is defined
   (PORTED in rust/build.rs) this C version is compiled as NySTWWorkList_ReplaceLast_c. */
#ifdef NY_RUST_NySTWWorkList_ReplaceLast
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
int
NY_C_NAME(NySTWWorkList_ReplaceLast)(NySTWWorkList *w, PyObject *ob)
{
    if (!w->used_size) {
        PyErr_SetString(PyExc_IndexError, "replace last in empty list");
        return -1;
    }
#ifndef Py_GIL_DISABLED
    if (NyNodeSet_setobj(&w->keepalive, ob) == -1)
        return -1;
#endif
    w->arr[w->used_size - 1] = ob;
    return 0;
}
#undef NY_C_NAME
