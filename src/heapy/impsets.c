#define PY_SSIZE_T_CLEAN
#include <Python.h>

#include "../include/guppy.h"
#include "../include/pythoncapi_compat.h"

#include "impsets.h"
#include "heapy.h"
#include "stoptheworld.h"

/* For function pointers only */
static NyNodeSet_Exports nodeset_exports;

#if defined (__STDC_VERSION__) && __STDC_VERSION__ >= 202311L
# define NODESET_EXPORTED_FUNC(attr) \
    ((typeof(nodeset_exports.attr))_Py_atomic_load_ptr_relaxed(&nodeset_exports.attr))
#elif defined(__GNUC__) || defined(__clang__)
# define NODESET_EXPORTED_FUNC(attr) \
    ((__typeof__(nodeset_exports.attr))_Py_atomic_load_ptr_relaxed(&nodeset_exports.attr))
#else
# define NODESET_EXPORTED_FUNC(attr) \
    ((NyNodeSet_Exports){.attr = (_Py_atomic_load_ptr_relaxed(&nodeset_exports.attr))}).attr
#endif

/* NyMutNodeSet_New: ported to Rust (rust/src/sets.rs). While NY_RUST_NyMutNodeSet_New is defined
   (PORTED in rust/build.rs) this C version is compiled as NyMutNodeSet_New_c. */
#ifdef NY_RUST_NyMutNodeSet_New
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
NyNodeSetObject *
NY_C_NAME(NyMutNodeSet_New)(struct SetscState *ms)
{
    return NODESET_EXPORTED_FUNC(newMut)(ms);
}
#undef NY_C_NAME

/* NyMutNodeSet_NewHiding: ported to Rust (rust/src/sets.rs). While NY_RUST_NyMutNodeSet_NewHiding is defined
   (PORTED in rust/build.rs) this C version is compiled as NyMutNodeSet_NewHiding_c. */
#ifdef NY_RUST_NyMutNodeSet_NewHiding
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
NyNodeSetObject *
NY_C_NAME(NyMutNodeSet_NewHiding)(struct SetscState *ms, PyObject *tag)
{
    return NODESET_EXPORTED_FUNC(newMutHiding)(ms, tag);
}
#undef NY_C_NAME

/* NyMutNodeSet_NewFlags: ported to Rust (rust/src/sets.rs). While NY_RUST_NyMutNodeSet_NewFlags is defined
   (PORTED in rust/build.rs) this C version is compiled as NyMutNodeSet_NewFlags_c. */
#ifdef NY_RUST_NyMutNodeSet_NewFlags
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
NyNodeSetObject *
NY_C_NAME(NyMutNodeSet_NewFlags)(struct SetscState *ms, int flags)
{
    return NODESET_EXPORTED_FUNC(newMutFlags)(ms, flags);
}
#undef NY_C_NAME

/* NyNodeSet_setobj: ported to Rust (rust/src/sets.rs). While NY_RUST_NyNodeSet_setobj is defined
   (PORTED in rust/build.rs) this C version is compiled as NyNodeSet_setobj_c. */
#ifdef NY_RUST_NyNodeSet_setobj
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
int
NY_C_NAME(NyNodeSet_setobj)(NyNodeSetObject *v, PyObject *obj)
{
    return NODESET_EXPORTED_FUNC(setobj)(v, obj);
}
#undef NY_C_NAME

/* NyNodeSet_clrobj: ported to Rust (rust/src/sets.rs). While NY_RUST_NyNodeSet_clrobj is defined
   (PORTED in rust/build.rs) this C version is compiled as NyNodeSet_clrobj_c. */
#ifdef NY_RUST_NyNodeSet_clrobj
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
int
NY_C_NAME(NyNodeSet_clrobj)(NyNodeSetObject *v, PyObject *obj)
{
    return NODESET_EXPORTED_FUNC(clrobj)(v, obj);
}
#undef NY_C_NAME


/* NyNodeSet_hasobj: ported to Rust (rust/src/sets.rs). While NY_RUST_NyNodeSet_hasobj is defined
   (PORTED in rust/build.rs) this C version is compiled as NyNodeSet_hasobj_c. */
#ifdef NY_RUST_NyNodeSet_hasobj
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
int
NY_C_NAME(NyNodeSet_hasobj)(NyNodeSetObject *v, PyObject *obj)
{
    return NODESET_EXPORTED_FUNC(hasobj)(v, obj);
}
#undef NY_C_NAME

/* NyNodeSet_iterate: ported to Rust (rust/src/sets.rs). While NY_RUST_NyNodeSet_iterate is defined
   (PORTED in rust/build.rs) this C version is compiled as NyNodeSet_iterate_c. */
#ifdef NY_RUST_NyNodeSet_iterate
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
int
NY_C_NAME(NyNodeSet_iterate)(NyNodeSetObject *ns,
                      int (*visit)(PyObject *, void *),
                      void *arg)
{
    return NODESET_EXPORTED_FUNC(iterate)(ns, visit, arg);;
}
#undef NY_C_NAME


/* NyImmNodeSet_NewCopy: ported to Rust (rust/src/sets.rs). While NY_RUST_NyImmNodeSet_NewCopy is defined
   (PORTED in rust/build.rs) this C version is compiled as NyImmNodeSet_NewCopy_c. */
#ifdef NY_RUST_NyImmNodeSet_NewCopy
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
NyNodeSetObject *
NY_C_NAME(NyImmNodeSet_NewCopy)(NyNodeSetObject *v)
{
    return NODESET_EXPORTED_FUNC(newImmCopy)(v);
}
#undef NY_C_NAME

/* NyImmNodeSet_NewSingleton: ported to Rust (rust/src/sets.rs). While NY_RUST_NyImmNodeSet_NewSingleton is defined
   (PORTED in rust/build.rs) this C version is compiled as NyImmNodeSet_NewSingleton_c. */
#ifdef NY_RUST_NyImmNodeSet_NewSingleton
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
NyNodeSetObject *
NY_C_NAME(NyImmNodeSet_NewSingleton)(struct SetscState *ms, PyObject *element, PyObject *hiding_tag)
{
    return NODESET_EXPORTED_FUNC(newImmSingleton)(ms, element, hiding_tag);
}
#undef NY_C_NAME

/* NyNodeSet_be_immutable: ported to Rust (rust/src/sets.rs). While NY_RUST_NyNodeSet_be_immutable is defined
   (PORTED in rust/build.rs) this C version is compiled as NyNodeSet_be_immutable_c. */
#ifdef NY_RUST_NyNodeSet_be_immutable
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
int
NY_C_NAME(NyNodeSet_be_immutable)(NyNodeSetObject **nsp)
{
    return NODESET_EXPORTED_FUNC(be_immutable)(nsp);
}
#undef NY_C_NAME

/* NySTWMutNodeSet_InitOnStack: ported to Rust (rust/src/sets.rs). While NY_RUST_NySTWMutNodeSet_InitOnStack is defined
   (PORTED in rust/build.rs) this C version is compiled as NySTWMutNodeSet_InitOnStack_c. */
#ifdef NY_RUST_NySTWMutNodeSet_InitOnStack
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
int
NY_C_NAME(NySTWMutNodeSet_InitOnStack)(struct SetscState *ms, NyNodeSetObject *v)
{
    NY_ASSERT_WORLD_STOPPED();
    return NODESET_EXPORTED_FUNC(initStw)(ms, v);
}
#undef NY_C_NAME

/* NySTWMutNodeSet_Destroy: ported to Rust (rust/src/sets.rs). While NY_RUST_NySTWMutNodeSet_Destroy is defined
   (PORTED in rust/build.rs) this C version is compiled as NySTWMutNodeSet_Destroy_c. */
#ifdef NY_RUST_NySTWMutNodeSet_Destroy
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
void
NY_C_NAME(NySTWMutNodeSet_Destroy)(NyNodeSetObject *v)
{
    NY_ASSERT_WORLD_STOPPED();
    NODESET_EXPORTED_FUNC(destroyStw)(v);
}
#undef NY_C_NAME

/* import_sets: ported to Rust (rust/src/sets.rs). While NY_RUST_import_sets is defined
   (PORTED in rust/build.rs) this C version is compiled as import_sets_c. */
#ifdef NY_RUST_import_sets
# define NY_C_NAME(name) name##_c
#else
# define NY_C_NAME(name) name
#endif
int
NY_C_NAME(import_sets)(struct HeapycState *ms)
{
    ms->nodeset_exports = PyCapsule_Import("guppy.sets.setsc.NyNodeSet_Exports", 0);
    if (!ms->nodeset_exports)
        return -1;

    _Py_atomic_store_ptr_relaxed(&nodeset_exports.newMut,
                                 ms->nodeset_exports->newMut);
    _Py_atomic_store_ptr_relaxed(&nodeset_exports.newMutHiding,
                                 ms->nodeset_exports->newMutHiding);
    _Py_atomic_store_ptr_relaxed(&nodeset_exports.newMutFlags,
                                 ms->nodeset_exports->newMutFlags);
    _Py_atomic_store_ptr_relaxed(&nodeset_exports.setobj,
                                 ms->nodeset_exports->setobj);
    _Py_atomic_store_ptr_relaxed(&nodeset_exports.clrobj,
                                 ms->nodeset_exports->clrobj);
    _Py_atomic_store_ptr_relaxed(&nodeset_exports.hasobj,
                                 ms->nodeset_exports->hasobj);
    _Py_atomic_store_ptr_relaxed(&nodeset_exports.iterate,
                                 ms->nodeset_exports->iterate);
    _Py_atomic_store_ptr_relaxed(&nodeset_exports.newImmCopy,
                                 ms->nodeset_exports->newImmCopy);
    _Py_atomic_store_ptr_relaxed(&nodeset_exports.newImmSingleton,
                                 ms->nodeset_exports->newImmSingleton);
    _Py_atomic_store_ptr_relaxed(&nodeset_exports.be_immutable,
                                 ms->nodeset_exports->be_immutable);
    _Py_atomic_store_ptr_relaxed(&nodeset_exports.initStw,
                                 ms->nodeset_exports->initStw);
    _Py_atomic_store_ptr_relaxed(&nodeset_exports.destroyStw,
                                 ms->nodeset_exports->destroyStw);
    return 0;
}
#undef NY_C_NAME
