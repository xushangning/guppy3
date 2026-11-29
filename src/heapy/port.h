#ifndef NY_PORT_H
#define NY_PORT_H

/* Prototypes of heapyc functions that used to be `static` in their C file and
   are now either implemented in Rust (rust/src) or called from Rust.
   Read by bindgen (rust/wrapper.h) and included by the C files that define
   or call them. Keep entries grouped by the C file they came from. */

/* ExtraType.xt_trav_code values (were private to hv.c) */
#define XT_ERROR    0
#define XT_HE       1
#define XT_TP       2
#define XT_NO       3
#define XT_HD       4
#define XT_HI       5

/* ---- C functions called from Rust ------------------------------------- */

/* hv.c */
PyObject *NyHeapView_SubTypeNew(PyTypeObject *type, PyObject *root, PyTupleObject *heapdefs);
Py_ssize_t hv_get_member_offset(PyTypeObject *type, char *member_name);

/* rootstate.c */
PyObject *rootstate_getattr_unlocked(PyObject *obj, PyObject *name);

/* ---- Functions implemented in Rust, used by the remaining C ---------- */

/* rust/src/hv.rs */
PyObject *hv_new(PyTypeObject *type, PyObject *args, PyObject *kwds);
PyObject *hv_register__hiding_tag__type(NyHeapViewObject *hv, PyObject *args, PyObject *kwds);
PyObject *hv_register_hidden_exact_type(NyHeapViewObject *hv, PyObject *args, PyObject *kwds);
int xt_no_traverse(struct ExtraType *xt, PyObject *obj, visitproc visit, void *arg);
int xt_he_traverse(struct ExtraType *xt, PyObject *obj, visitproc visit, void *arg);

/* rust/src/hv_cli.rs: hv_cli_none (declared in hv.h) */

/* rust/src/rootstate.rs */
PyObject *rootstate_getattr(PyObject *obj, PyObject *name);

#endif /* NY_PORT_H */
