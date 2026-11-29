# Developing guppy3's Rust port of heapyc

`guppy.heapy.heapyc` is implemented in Rust (`rust/`). The original C
(`src/heapy/`) is kept unmodified from upstream as a reference; it is not
compiled. `guppy.sets.setsc` is still a plain C extension.

Target: CPython 3.14, GIL build, Linux. Free-threaded builds, other Python
versions, Windows and macOS are out of scope.

## Layout

| Path | What |
|---|---|
| `rust/src/*.rs` | The port, one module per C area (`hv.rs`, `xt.rs`, `nodegraph.rs`, `rootstate.rs`, `stdtypes.rs`, `cli_*.rs`, ...) |
| `rust/src/tables.rs` | Docstrings, method/member/getset/slot tables, type specs |
| `rust/src/data.rs` | Module definition and other shared data; init routines |
| `rust/src/ffi.rs` | bindgen output (CPython 3.14 internals + guppy headers) |
| `rust/build.rs` | bindgen and the wrappers for CPython's `static inline` helpers |
| `rust/wrapper.h` | Headers bindgen reads |
| `rust/tools/gen_tables.py` | Generated the first `tables.rs` from the C |
| `rust/tools/v314.py` | Prints a C file with its version `#if`s resolved for 3.14 (useful for reading the C) |

## Setup

- **Python 3.14** in a venv, for example `uv venv -p 3.14 .venv`, then `. .venv/bin/activate`.
- **Rust nightly.** It is pinned by `rust-toolchain.toml`, and rustup installs it on first build. Nightly is used for `#[thread_local]` (see `stw.rs`).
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
- **Debug assertions are on in every profile**, mirroring the C build's `-UNDEBUG`.
- **CI** (`.github/workflows/workflow.yml`) runs on pull requests and pushes to `master`: Linux / 3.14, tracemalloc on and off, from a checkout and from the sdist.

## Changing or adding code

- Upstream headers under `src/heapy` and `src/sets` are read by bindgen for the
  structs Rust shares with them; don't edit them. Structs that were private to
  a C file are defined in Rust.
- Callbacks handed to CPython or setsc are `unsafe extern "C" fn`s whose body
  is wrapped in `ffi_guard(|| unsafe { ... })` (`guard.rs`), so a panic becomes
  a `SystemError` instead of unwinding into C.
- Follow CPython's conventions: NULL or -1 with an exception set, new versus
  borrowed references.

## Useful helpers

- **`util.rs`:**
  - `Owned`, which drops a reference at scope end;
  - `as_visitproc!`, which casts typed visit callbacks;
  - `visit!`, the `Py_VISIT` equivalent;
  - tuple-like structs (`TupleLikeHead`, `tuplelike_new`);
  - `module_state` and `type_state`, which find the `HeapycState`;
  - `py_str`, `py_bool`, `none`.
- **`stw.rs`:** guards for a stop-the-world section (`StopWorld`, declared first so it drops last), work lists (`WorkList`) and stack node sets (`StackNodeSet`).
- **`hv_cli.rs`:** `classifier_def`, `classify_fn!`, `classify`, `memoized_kind`, `memo_setdefault`, for writing classifiers.
- **`internals.rs`:** interpreter-state offsets adjusted with `_PyRuntime.debug_offsets` (`gil_adj`, `adjusted`).
- **CPython types:** core object types (`PyObject`, `PyTypeObject`, ...) come from `pyo3_ffi`. CPython internals and guppy structs come from bindgen (`ffi`). A `static inline` CPython helper can be added to the `allowlist_function` list in `build.rs`; bindgen's `wrap_static_fns` then generates a callable wrapper.
- **`tables.rs`** is ordinary Rust source now. Edit it directly and don't re-run the generator, which would overwrite manual changes.
