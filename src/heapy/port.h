#ifndef NY_PORT_H
#define NY_PORT_H

typedef struct ExtraType ExtraType;
typedef struct NyHeapViewObject NyHeapViewObject;
typedef struct NyNodeGraphObject NyNodeGraphObject;
typedef struct NyNodeSetObject NyNodeSetObject;
typedef struct NyObjectClassifierObject NyObjectClassifierObject;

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
void hv_set_null_metatype_error(PyTypeObject *type);
int xt_traverse(ExtraType *xt, PyObject *obj, visitproc visit, void *arg);
int hv_is_obj_hidden(NyHeapViewObject *hv, PyObject *obj);
int hv_cleanup_mutset(NyHeapViewObject *hv, NyNodeSetObject *ns);
int hv_update_static_types(NyHeapViewObject *hv, PyObject *it);

/* nodegraph.c */
NyNodeGraphObject *NyNodeGraph_SubtypeNew(PyTypeObject *type);
void ng_maybesortetc(NyNodeGraphObject *ng);

/* rootstate.c */
PyObject *rootstate_getattr_unlocked(PyObject *obj, PyObject *name);

/* ---- Functions implemented in Rust, used by the remaining C ---------- */

/* rust/src/hv.rs */
PyObject *hv_new(PyTypeObject *type, PyObject *args, PyObject *kwds);
PyObject *hv_register__hiding_tag__type(NyHeapViewObject *hv, PyObject *args, PyObject *kwds);
PyObject *hv_register_hidden_exact_type(NyHeapViewObject *hv, PyObject *args, PyObject *kwds);
int xt_no_traverse(struct ExtraType *xt, PyObject *obj, visitproc visit, void *arg);
int xt_he_traverse(struct ExtraType *xt, PyObject *obj, visitproc visit, void *arg);
/* hv_heap is declared in hv.h */
PyObject *hv_indisize_sum(NyHeapViewObject *self, PyObject *arg);
PyObject *hv_relate(NyHeapViewObject *self, PyObject *args, PyObject *kwds);
NyNodeSetObject *hv_relimg(NyHeapViewObject *hv, PyObject *S);
int hv_set_limitframe(NyHeapViewObject *self, PyObject *arg, void *unused);
PyObject *hv_get_limitframe(NyHeapViewObject *self, void *unused);
PyObject *hv_update_referrers(NyHeapViewObject *self, PyObject *args);

/* rust/src/nodegraph.rs */
PyObject *ng_new(PyTypeObject *type, PyObject *args, PyObject *kwds);
PyObject *ng_get_domain(NyNodeGraphObject *ng, void *closure);
PyObject *ng_get_range(NyNodeGraphObject *ng, void *closure);
NyNodeSetObject *ng_relimg(NyNodeGraphObject *ng, PyObject *S);
PyObject *ng_domain_covers(NyNodeGraphObject *ng, PyObject *X);
PyObject *ng_clear_method(NyNodeGraphObject *ng, PyObject *arg_notused);

/* rust/src/hv_cli.rs: hv_cli_none (declared in hv.h) */

/* rust/src/hv_cli.rs, cli_and.rs, cli_dictof.rs: the hv_cli_* constructors
   are declared in hv.h */
Py_hash_t nodetuple_hash(PyTupleObject *v);
PyObject *nodetuple_richcompare(PyObject *v, PyObject *w, int op);

/* rust/src/classifier.rs */
PyObject *cli_select(NyObjectClassifierObject *self, PyObject *args);
PyObject *cli_epartition(NyObjectClassifierObject *self, PyObject *iterable);

/* rust/src/rootstate.rs */
PyObject *rootstate_getattr(PyObject *obj, PyObject *name);

#endif /* NY_PORT_H */
