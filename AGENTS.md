# Developing guppy3's Rust heapyc

`guppy.heapy.heapyc` is written in Rust on [pyo3](https://pyo3.rs) (`rust/`).
The original C (`src/heapy/`) is kept unmodified from upstream as a reference
for reading; it is not compiled. `guppy.sets.setsc` is still a plain C
extension, which heapyc uses through its capsule.

Target: CPython 3.14, GIL build, Linux. Free-threaded builds (refused by
`build.rs`), other Python versions, Windows and macOS are out of scope.
pyo3 modules load in one interpreter only, so importing heapyc in a
subinterpreter raises ImportError (the C module allowed it).

## Layout

| Path | What |
|---|---|
| `rust/src/lib.rs`, `module.rs` | The `#[pymodule]`, module functions, module init |
| `rust/src/heapview.rs` | HeapView: per-type rules (sizing, traversal, hiding, relating) and the heap walks |
| `rust/src/nodegraph.rs` | NodeGraph and its iterator |
| `rust/src/classifier.rs` | ObjectClassifier, the `Classify` trait and helpers shared by the classifiers |
| `rust/src/classifier/*.rs` | One module per kind of classifier (`HV.cli_*`): `simple` (none, type, id, idset, indisize), `and`, `dictof`, `findex`, `inrel`, `prod`, `rcs`, `user`; each exposes a `new` |
| `rust/src/relation.rs` | Relation |
| `rust/src/horizon.rs` | Horizon and its PyRefTracer callback |
| `rust/src/rootstate.rs`, `internals.rs` | RootState: interpreter and thread states, via CPython internals |
| `rust/src/stdtypes.rs` | Heap definitions (traverse/relate) of builtin types |
| `rust/src/nodetuple.rs` | NodeTuple, a raw type from a spec (a var-sized tuple subtype cannot be a pyclass) |
| `rust/src/sets.rs` | `NodeSet`, a safe wrapper over setsc's `NyNodeSet_Exports` |
| `rust/src/gil.rs`, `visit.rs`, `iterate.rs`, `util.rs` | Shared helpers (below) |
| `rust/src/ffi.rs`, `rust/wrapper.h`, `rust/build.rs` | bindgen over CPython 3.14 internals and the guppy headers whose ABI is shared |
| `rust/tools/v314.py` | Prints a C file with its version `#if`s resolved for 3.14, for reading the upstream C |

## Setup

- **Python 3.14** in a venv, for example `uv venv -p 3.14 .venv`, then `. .venv/bin/activate`.
- **Rust stable**, pinned by `rust-toolchain.toml` (rustup installs it, with clippy and rustfmt).
- **libclang** for bindgen, e.g. `libclang-dev` on Debian/Ubuntu. If several LLVM versions are installed, set `LIBCLANG_PATH` and `CLANG_PATH` to the same one. Otherwise bindgen can mix one version's libclang with another's builtin headers and fail to parse CPython's headers.

## Build and test

```bash
pip install setuptools setuptools-rust
python setup.py build_ext --inplace          # debug build (cargo dev profile)
python setup.py build_rust --inplace --release
```

```bash
python -c 'from guppy import hpy, heapy; hpy().test(); heapy.heapyc.xmemstats()'
```

- **Faster feedback:** run one test module, e.g. `python -c 'from guppy.heapy.test import test_heapyc as t; t.test_main()'`. `test_heapyc` exercises the extension directly; `test_Path`, `test_View`, `test_RefPat` and `test_Classifiers` cover it through the Python layer.
- **Also run with `PYTHONTRACEMALLOC=1`**, which exercises the `cli_prod` classifier.
- **Lints:** `cargo clippy` and `cargo fmt` in `rust/` (set `PYO3_PYTHON` to the venv's python for a bare cargo build).
- **Debug assertions are on in every profile**, mirroring the C build's `-UNDEBUG`.
- **CI** (`.github/workflows/workflow.yml`) runs on pull requests and pushes to `master`: Linux / 3.14, tracemalloc on and off, from a checkout and from the sdist.

## Conventions

- **pyo3 throughout.** Python-visible types are `#[pyclass(module = "guppy.heapy.heapyc", frozen, immutable_type)]` (plus `subclass` where the C type was a base type); methods are `#[pymethods]`; errors are `PyResult`/`PyErr`; references are `Bound`/`Py`. Keep docstrings (the `///` comments of Python-visible items, which pyo3 turns into `__doc__`) and `text_signature` as the C had them. Write them as `///` comments, even though that drops trailing whitespace (`text_signature = None` for C `METH_VARARGS` methods, `"($self, /)"` / `"($self, object, /)"` for `METH_NOARGS` / `METH_O`).
- **Mutable fields go in a `GilCell`** (`gil.rs`), a `RefCell` keyed on the GIL token. Classes are `frozen`, so reentrant calls never fail pyo3's borrow check. Keep borrows short: don't call Python code or drop references while one is held.
- **`__traverse__` must not hold a borrow while visiting.** A heap walk's visitor can reenter the object being traversed. Copy the pointers out and use `gil::visit_ptrs`.
- **Walks are closures.** `visit::with_visitor` turns a closure into a C `visitproc` (errors and panics come back as Rust values). `HeapView::traverse`, `NodeSet::for_each` and `iterate::for_each_item` build on it. Return `CONTINUE` / `BREAK` / `Err`.
- **Classifiers** live in `classifier/`, one module each: a private struct implementing `classifier::Classify` and a `new` that wraps it with `ObjectClassifier::new`, called by the matching HeapView method. Kinds are memoized in the caller's dicts (`util::memo_kind`) so they compare by identity.
- **`unsafe` stays at the C boundaries:** CPython internals (`rootstate.rs`, `stdtypes.rs`, `internals.rs`), the heap-definition hooks (`NyHeapDef`, `NyHeapTraverse`, `NyHeapRelate`, shared with setsc and other extensions), setsc's exports and NodeTuple. Each `unsafe` block gets a `// SAFETY:` comment. C-ABI callbacks wrap their body in `guard::ffi_guard` so a panic becomes a `SystemError` instead of unwinding into C.
- **CPython internals:** `ffi` has the structs bindgen generated; interpreter-state offsets are corrected with `_PyRuntime.debug_offsets` (`internals.rs`). A `static inline` CPython helper can be added to the `allowlist_function` list in `build.rs`; bindgen's `wrap_static_fns` then generates a callable wrapper.
- **Don't edit `src/`.** It is upstream's code: bindgen reads `heapdef.h`, `stdtypes.h` and `sets/nodeset.h` from it, and setsc is built from it.

## Known differences from the C module

Found by dumping every heapyc type's attributes, flags and docstrings and
diffing against an upstream C build. Each is a consequence of using pyo3 or
of a decision made during the port:

- **Attributes are getset descriptors, not member descriptors.** pyo3 exposes
  fields through `#[getter]`/`#[setter]` functions; it has no way to declare
  C `tp_members` on a pyclass. Reading, writing and deleting behave the same.
- **Types don't list a `__getattribute__` slot wrapper.** The C type specs set
  `tp_getattro` to `PyObject_GenericGetAttr` explicitly; pyo3 leaves it
  inherited from `object`. Lookup is the same.
- **`RootStateType` and `Horizon` are GC types.** pyo3 sets
  `Py_TPFLAGS_HAVE_GC` and a `tp_traverse` on every pyclass, with no way to
  opt out, so that Python subclasses that add a `__dict__` or slots stay
  collectable. The C left the flag off these two because they hold no
  references the collector needs. Each instance carries a 16-byte GC header
  (heapy's size figures include it), and both now appear in
  `gc.get_objects()`. Avoiding this would mean raw type specs, as for
  NodeTuple, which isn't worth it for two small types.
- **The NodeGraph iterator type is named `nodegraph_iterator`,** not
  `nodegraph-iterator`: pyo3 requires a class name to be a Rust identifier.
- **Docstrings lose trailing whitespace** (trailing spaces on a line and the
  final newline), and the empty ones (`Relation`, `HeapView.cli_user_defined`)
  are None instead of `''` and `'\n'`. Docstrings are written as `///` doc
  comments, which can't express trailing whitespace; readable source was
  preferred over byte-exact docstrings.
- **`ObjectClassifier.self` is a fresh tuple on each access** (or the
  HeapView, for the simple classifiers). The C kept each classifier's state
  in a tuple whose items doubled as struct fields and returned that object.
  The Rust classifiers keep typed fields instead and build the tuple, with
  the same items in the same order, on request.
- **Importing heapyc in a subinterpreter raises ImportError.** pyo3 modules
  keep process-wide state and refuse to load in a second interpreter (pyo3
  issue #576); the C module declared per-interpreter support. heapy itself
  never does this.
- **`cli_findex` with an ordering comparison (`<`, `<=`, `>`, `>=`) on a
  classifier that has no ordering** (e.g. `cli_and`) raises ValueError when it
  classifies; the C dereferenced a NULL function pointer there.
