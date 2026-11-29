#ifndef NY_PORT_H
#define NY_PORT_H

typedef struct ExtraType ExtraType;
typedef struct NyHeapViewObject NyHeapViewObject;
typedef struct NyNodeGraphObject NyNodeGraphObject;
typedef struct NyNodeSetObject NyNodeSetObject;
typedef struct NyObjectClassifierObject NyObjectClassifierObject;
typedef struct NyRelationObject NyRelationObject;
typedef struct NyHeapRelate NyHeapRelate;
typedef struct NyHeapTraverse NyHeapTraverse;

#include <stdbool.h>

#include "classifier.h"

/* Horizon objects and their registry (were private to horizon.c) */
typedef struct _NyHorizonObject {
    PyObject_HEAD
    struct _NyHorizonObject *next;
    NyNodeSetObject *hs;
    bool installed;
} NyHorizonObject;

struct NyHorizonRegistry {
    NyHorizonObject *horizons;
#if NY_MASKED_VERSION_HEX >= Py_PACK_VERSION(3, 15)
    int replaced;
#elif NY_MASKED_VERSION_HEX < Py_PACK_VERSION(3, 13)
    PyObject *types;
#endif
};
extern struct NyHorizonRegistry rm;
#if NY_MASKED_VERSION_HEX >= Py_PACK_VERSION(3, 13)
extern PyMutex rm_mutex;
extern PyMutex tracer_mutex;
#endif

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

/* nodegraph.c */
typedef struct {
    PyObject_HEAD
    NyNodeGraphObject *nodegraph;
    Py_ssize_t i;
    Py_ssize_t oldsize;
} NyNodeGraphIterObject;

/* hv_cli_rel.c; NYTUPLELIKE_HEAD comes from hv.h */
#ifdef NYTUPLELIKE_HEAD
typedef struct {
    /* Mimics a tuple - xxx should perhaps make a proper object/use tuple macros?! */
    NYTUPLELIKE_HEAD
    NyHeapViewObject *hv;
    NyNodeGraphObject *rg;
    NyRelationObject *rel;
    PyObject *memokind, *memorel, *memorel_stw;
} InRelObject;
#endif
extern NyObjectClassifierDef hv_cli_inrel_def;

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

/* hv_cli_rel.c */
PyObject *NyRelation_SubTypeNew(PyTypeObject *type, int kind, PyObject *relator);
NyRelationObject *NyRelation_New(struct HeapycState *ms, int kind, PyObject *relator);

/* horizon.c */
int horizon_install(void);
int horizon_update_trav(PyObject *obj, NyHorizonObject *ta);
#if NY_MASKED_VERSION_HEX >= Py_PACK_VERSION(3, 13)
int horizon_tracer(PyObject *v, PyRefTracerEvent event, void *data);
#endif

/* rootstate.c */
PyObject *rootstate_getattr_unlocked(PyObject *obj, PyObject *name);
PyObject *rootstate_dir_unlocked(PyObject *self, PyObject *args);

/* xmemstats.c: symbols looked up at init, NULL if unavailable */
#include <stdio.h>
extern void (*dlptr_malloc_stats)(void);
extern int (*dlptr__PyObject_DebugMallocStats)(FILE *out);
extern Py_ssize_t *dlptr__Py_RefTotal;

/* ---- Functions implemented in Rust, used by the remaining C ---------- */

/* rust/src/hv.rs */
PyObject *hv_new(PyTypeObject *type, PyObject *args, PyObject *kwds);
PyObject *hv_register__hiding_tag__type(NyHeapViewObject *hv, PyObject *args, PyObject *kwds);
PyObject *hv_register_hidden_exact_type(NyHeapViewObject *hv, PyObject *args, PyObject *kwds);
int xt_no_traverse(struct ExtraType *xt, PyObject *obj, visitproc visit, void *arg);
int xt_he_traverse(struct ExtraType *xt, PyObject *obj, visitproc visit, void *arg);

/* rust/src/xt.rs: HeapView traversal core and type slots */
int hv_gc_traverse(NyHeapViewObject *hv, visitproc visit, void *arg);
int hv_gc_clear(NyHeapViewObject *hv);
void hv_dealloc(PyObject *v);
size_t hv_default_size(PyObject *obj);
size_t xt_error_size(PyObject *obj);
int xt_default_relate(struct ExtraType *xt, NyHeapRelate *r);
int xt_hd_relate(struct ExtraType *xt, NyHeapRelate *r);
int xt_inherited_relate(struct ExtraType *xt, NyHeapRelate *r);
int xt_error_relate(struct ExtraType *xt, NyHeapRelate *r);
int xt_error_traverse(struct ExtraType *xt, PyObject *obj, visitproc visit, void *arg);
int xt_tp_traverse(struct ExtraType *xt, PyObject *obj, visitproc visit, void *arg);
int xt_hd_traverse(struct ExtraType *xt, PyObject *obj, visitproc visit, void *arg);
/* hv_heap is declared in hv.h */
PyObject *hv_indisize_sum(NyHeapViewObject *self, PyObject *arg);
PyObject *hv_relate(NyHeapViewObject *self, PyObject *args, PyObject *kwds);
NyNodeSetObject *hv_relimg(NyHeapViewObject *hv, PyObject *S);
int hv_set_limitframe(NyHeapViewObject *self, PyObject *arg, void *unused);
PyObject *hv_get_limitframe(NyHeapViewObject *self, void *unused);
PyObject *hv_update_referrers(NyHeapViewObject *self, PyObject *args);
PyObject *hv_numedges(NyHeapViewObject *self, PyObject *args);
PyObject *hv_reachable(NyHeapViewObject *self, PyObject *args, PyObject *kwds);
PyObject *hv_reachable_x(NyHeapViewObject *self, PyObject *args, PyObject *kwds);
PyObject *hv_shpathstep(NyHeapViewObject *self, PyObject *args, PyObject *kwds);
PyObject *hv_update_referrers_completely(NyHeapViewObject *self, PyObject *args);
PyObject *hv_delete_extra_type(NyHeapViewObject *hv, PyObject *wr);
PyObject *hv_update_dictowners(NyHeapViewObject *self, PyObject *args);

/* rust/src/relation.rs */
PyObject *rel_new(PyTypeObject *type, PyObject *args, PyObject *kwds);
Py_hash_t rel_hash(NyRelationObject *op);
PyObject *rel_richcompare(PyObject *v, PyObject *w, int op);
void rel_dealloc(NyRelationObject *op);
int rel_traverse(NyRelationObject *op, visitproc visit, void *arg);
int rel_clear(NyRelationObject *op);

/* rust/src/horizon.rs */
PyObject *horizon_new(PyTypeObject *type, PyObject *args, PyObject *kwds);
PyObject *horizon_news(NyHorizonObject *self, PyObject *arg);
void horizon_dealloc(NyHorizonObject *v);

/* rust/src/nodegraph.rs: methods and type slots (NyNodeGraph_* are in
   nodegraph.h) */
int ngiter_clear(NyNodeGraphIterObject *it);
void ngiter_dealloc(NyNodeGraphIterObject *it);
int ngiter_traverse(NyNodeGraphIterObject *it, visitproc visit, void *arg);
PyObject *ngiter_iternext(NyNodeGraphIterObject *ngi);
int ng_gc_clear(NyNodeGraphObject *ng);
void ng_dealloc(PyObject *v);
int ng_gc_traverse(NyNodeGraphObject *ng, visitproc visit, void *arg);
PyObject *ng_add_edges_n1(NyNodeGraphObject *ng, PyObject *args);
Py_ssize_t ng_length(PyObject *_ng);
PyObject *ng_subscript(NyNodeGraphObject *ng, PyObject *obj);
int ng_ass_sub(NyNodeGraphObject *ng, PyObject *v, PyObject *w);
PyObject *ng_new(PyTypeObject *type, PyObject *args, PyObject *kwds);
PyObject *ng_get_domain(NyNodeGraphObject *ng, void *closure);
PyObject *ng_get_range(NyNodeGraphObject *ng, void *closure);
NyNodeSetObject *ng_relimg(NyNodeGraphObject *ng, PyObject *S);
PyObject *ng_domain_covers(NyNodeGraphObject *ng, PyObject *X);
PyObject *ng_clear_method(NyNodeGraphObject *ng, PyObject *arg_notused);
PyObject *ng_add_edge(NyNodeGraphObject *ng, PyObject *args);
PyObject *ng_update(NyNodeGraphObject *ng, PyObject *arg);
PyObject *ng_updated(NyNodeGraphObject *ng, PyObject *arg);
PyObject *ng_copy(NyNodeGraphObject *ng, PyObject *notused);
PyObject *ng_iter(NyNodeGraphObject *v);
PyObject *ng_invert(NyNodeGraphObject *ng, void *notused);
PyObject *ng_inverted(NyNodeGraphObject *ng, void *notused);
PyObject *ng_as_flat_list(NyNodeGraphObject *ng, PyObject *arg);
PyObject *ng_domain_restricted(NyNodeGraphObject *ng, PyObject *X);

/* rust/src/hv_cli.rs: hv_cli_none (declared in hv.h) */

/* rust/src/hv_cli.rs, cli_and.rs, cli_dictof.rs: the hv_cli_* constructors
   are declared in hv.h */
Py_hash_t nodetuple_hash(PyTupleObject *v);
PyObject *nodetuple_richcompare(PyObject *v, PyObject *w, int op);
int nodetuple_traverse(PyObject *o, visitproc visit, void *arg);

/* rust/src/classifier.rs */
PyObject *cli_select(NyObjectClassifierObject *self, PyObject *args);
PyObject *cli_epartition(NyObjectClassifierObject *self, PyObject *iterable);
PyObject *cli_classify(NyObjectClassifierObject *self, PyObject *object);
PyObject *cli_partition(NyObjectClassifierObject *self, PyObject *args);
void cli_dealloc(NyObjectClassifierObject *op);
int cli_traverse(NyObjectClassifierObject *op, visitproc visit, void *arg);
int cli_clear(NyObjectClassifierObject *op);

/* rust/src/stdtypes.rs: heap definitions of builtin types (the table,
   NyStdTypes_HeapDef, is still in stdtypes.c) */
int dict_relate(NyHeapRelate *r);
int dict_traverse(NyHeapTraverse *ta);
int dictproxy_relate(NyHeapRelate *r);
int list_relate(NyHeapRelate *r);
int tuple_relate(NyHeapRelate *r);
int set_relate(NyHeapRelate *r);
int function_relate(NyHeapRelate *r);
int module_relate(NyHeapRelate *r);
int frame_relate(NyHeapRelate *r);
int frame_traverse(NyHeapTraverse *ta);
int traceback_relate(NyHeapRelate *r);
int cell_relate(NyHeapRelate *r);
int meth_relate(NyHeapRelate *r);
int code_traverse(NyHeapTraverse *ta);
int code_relate(NyHeapRelate *r);
int type_traverse(NyHeapTraverse *ta);
int type_relate(NyHeapRelate *r);

/* rootstate.c: correction for a 3.14.x change in the interpreter state
   layout (QSBR), set at module init */
extern ptrdiff_t heapy_py314_interp_qsbr_adj;

/* rust/src/rootstate.rs */
PyObject *rootstate_getattr(PyObject *obj, PyObject *name);
PyObject *rootstate_new(PyTypeObject *subtype, PyObject *args, PyObject *kwds);
PyObject *rootstate_dir(PyObject *self, PyObject *args);
PyObject *rootstate_repr(PyObject *op);
void rootstate_dealloc(void *arg);
int rootstate_relate_unlocked(NyHeapRelate *r);
int rootstate_traverse_unlocked(NyHeapTraverse *ta);

/* rust/src/module.rs: heapyc module functions */
PyObject *hp_has_deferred_refcount(PyObject *self, PyObject *op);
/* hp_xmemstats is declared in xmemstats.h */
int module_gc_traverse(PyObject *m, visitproc visit, void *arg);
int module_gc_clear(PyObject *m);
void module_free(void *mod);
int module_exec(PyObject *m);
void NyStdTypes_init_once(void);

#endif /* NY_PORT_H */
