#!/usr/bin/env python3
"""Generate rust/src/tables.rs from the C sources of heapyc.

Translates the type and module data of src/heapy/*.c (docstrings, method,
member, getset and slot tables, type specs) for CPython 3.14 (GIL build)
into Rust statics. Functions are referenced through crate::ffi (the C
names), so the PORTED switch in build.rs still picks the C or Rust version
of each function. Run from the repository root:

    python3 rust/tools/gen_tables.py > rust/src/tables.rs
"""
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HEAPY = ROOT / 'src' / 'heapy'
V314 = ROOT / 'rust' / 'tools' / 'v314.py'
FILES = ['hv.c', 'nodegraph.c', 'classifier.c', 'hv_cli_rel.c', 'hv_cli_and.c',
         'horizon.c', 'rootstate.c', 'heapyc.c', 'hv_cli.c', 'hv_cli_id.c',
         'hv_cli_idset.c', 'hv_cli_indisize.c', 'hv_cli_dictof.c', 'hv_cli_findex.c',
         'hv_cli_prod.c', 'hv_cli_rcs.c', 'hv_cli_user.c', 'xmemstats.c']


def view(name):
    return subprocess.run([sys.executable, str(V314), str(HEAPY / name)],
                          capture_output=True, text=True, check=True).stdout


def c_strings(text):
    """Concatenate the C string literals in text."""
    text = text.replace('\\\n', '')
    out = []
    for m in re.finditer(r'"((?:[^"\\\n]|\\.)*)"', text):
        out.append(bytes(m.group(1), 'latin-1').decode('unicode_escape'))
    return ''.join(out)


def rust_cstr(s):
    esc = s.replace('\\', '\\\\').replace('"', '\\"').replace('\n', '\\n').replace('\t', '\\t')
    return f'c"{esc}"'


def split_entries(body):
    """Top-level {...} entries of an array initializer."""
    entries, depth, start, in_str, i = [], 0, None, False, 0
    while i < len(body):
        c = body[i]
        if in_str:
            if c == '\\':
                i += 1
            elif c == '"':
                in_str = False
        elif c == '"':
            in_str = True
        elif c == '{':
            if depth == 0:
                start = i + 1
            depth += 1
        elif c == '}':
            depth -= 1
            if depth == 0:
                entries.append(body[start:i])
        i += 1
    return entries


def split_fields(entry):
    fields, depth, cur, in_str, i = [], 0, '', False, 0
    while i < len(entry):
        c = entry[i]
        if in_str:
            cur += c
            if c == '\\':
                i += 1
                cur += entry[i]
            elif c == '"':
                in_str = False
        elif c == '"':
            in_str = True
            cur += c
        elif c in '({':
            depth += 1
            cur += c
        elif c in ')}':
            depth -= 1
            cur += c
        elif c == ',' and depth == 0:
            fields.append(cur.strip())
            cur = ''
        else:
            cur += c
        i += 1
    if cur.strip():
        fields.append(cur.strip())
    return fields


def strip_comments(s):
    s = re.sub(r'/\*.*?\*/', '', s, flags=re.S)
    return re.sub(r'//[^\n]*', '', s)


def fnref(name):
    name = re.sub(r'^\([^)]*\)\s*', '', name.strip())  # drop casts
    if name in ('NULL', '0'):
        return None
    if name.startswith('Py') or name.startswith('_Py'):
        return f'py::{name}'
    return f'ffi::{name}'


def flags(expr):
    parts = [p.strip() for p in expr.split('|')]
    return ' | '.join(f'(ffi::{p} as c_int)' if not p.isdigit() else p for p in parts)


docs = {}       # name -> text
tables = []     # rust source chunks
specs = []

for fname in FILES:
    src = strip_comments(view(fname))
    for m in re.finditer(r'PyDoc_STRVAR\(\s*(\w+)\s*,(.*?)\);', src, re.S):
        docs[m.group(1)] = c_strings(m.group(2))
    for m in re.finditer(r'const char (\w+)\[\]\s*=\s*PyDoc_STR\((.*?)\);', src, re.S):
        docs[m.group(1)] = c_strings(m.group(2))
    off_type = None
    for m in re.finditer(r'#define OFF\(x\) offsetof\((\w+), x\)|(?:static )?(?:struct )?(PyMethodDef|PyMemberDef|PyGetSetDef|PyType_Slot) (\w+)\[\]\s*=\s*\{(.*?)\n\};', src, re.S):
        if m.group(1):
            off_type = m.group(1)
            continue
        kind, name, body = m.group(2), m.group(3), m.group(4)
        rows = []
        for e in split_entries('{' + body + '}')[0:1]:
            pass
        entries = split_entries(body)
        for e in entries:
            f = split_fields(e)
            if not f or f == ['0'] or f == ['0', 'NULL']:
                continue
            if kind == 'PyMethodDef':
                doc = f[3] if len(f) > 3 else 'NULL'
                rows.append(f'method({rust_cstr(c_strings(f[0]))}, fnptr!({fnref(f[1])}), {flags(f[2])}, {doc_ref(doc) if False else "DOC"})'.replace('DOC', 'XDOC:' + doc))
            elif kind == 'PyMemberDef':
                off = re.match(r'OFF\((\w+)\)', f[2]).group(1)
                off = 'self_' if off == 'self' else off
                doc = f[4] if len(f) > 4 else 'NULL'
                rows.append(f'member({rust_cstr(c_strings(f[0]))}, {flags(f[1])}, offset_of!(ffi::{off_type}, {off}) as isize, {flags(f[3])}, XDOC:{doc})')
            elif kind == 'PyGetSetDef':
                g = fnref(f[1]); st = fnref(f[2]) if len(f) > 2 else None
                doc = f[3] if len(f) > 3 else 'NULL'
                rows.append(f'getset({rust_cstr(c_strings(f[0]))}, {f"Some(fnptr!({g}))" if g else "None"}, {f"Some(fnptr!({st}))" if st else "None"}, XDOC:{doc})')
            elif kind == 'PyType_Slot':
                val = f[1]
                m2 = re.match(r'\(void \*\)(\w+)', val)
                if m2:
                    pv = f'XDOCPTR:{m2.group(1)}'
                else:
                    pv = f'{fnref(val)} as *mut c_void'
                rows.append(f'slot(ffi::{f[0]} as c_int, {pv})')
        if name not in ('ts_members',):
            tables.append((kind, name, rows))
    for m in re.finditer(r'PyType_Spec (\w+)\s*=\s*\{(.*?)\n\};', src, re.S):
        name, body = m.group(1), m.group(2)
        d = dict(re.findall(r'\.(\w+)\s*=\s*(.*?),\s*(?=\.|$)', body.strip() + ',', re.S))
        specs.append((name, d))


def doc_expr(doc):
    doc = doc.strip()
    if doc in ('NULL', '0'):
        return 'null()'
    if doc.startswith('"'):
        return f'{rust_cstr(c_strings(doc))}.as_ptr()'
    return f'{doc}.as_ptr()'


def fix(row):
    for _, tname, _ in tables:
        row = row.replace(f'ffi::{tname} as *mut c_void', f'(&raw mut {tname}) as *mut c_void')
    row = re.sub(r'XDOCPTR:(\w+)', lambda m: f'{m.group(1)}.as_ptr() as *mut c_void', row)
    row = re.sub(r'XDOC:(.*)\)$', lambda m: doc_expr(m.group(1)) + ')', row, flags=re.S)
    return row


type_of = {'PyMethodDef': 'py::PyMethodDef', 'PyMemberDef': 'py::PyMemberDef',
           'PyGetSetDef': 'py::PyGetSetDef', 'PyType_Slot': 'py::PyType_Slot'}
sentinel = {'PyMethodDef': 'method_end()', 'PyMemberDef': 'member_end()',
            'PyGetSetDef': 'getset_end()', 'PyType_Slot': 'slot(0, null_mut())'}

out = []
out.append('''//! Type and module data of heapyc: docstrings, method / member / getset /
//! slot tables and type specs. Initially generated by rust/tools/gen_tables.py
//! from the C sources (src/heapy/*.c, CPython 3.14 branches). Functions are
//! referenced through crate::ffi by their C names, so the PORTED list in
//! build.rs still selects the C or the Rust version of each one.
#![allow(non_upper_case_globals, unused_parens, clippy::all)]

use std::ffi::{c_int, c_uint, c_void, CStr};
use std::mem::{offset_of, size_of};
use std::ptr::{null, null_mut};

use pyo3_ffi as py;

use crate::ffi;

/// A function (extern C item) as the pointer type a table field expects.
macro_rules! fnptr {
    ($f:expr) => {
        unsafe { std::mem::transmute::<*const (), _>($f as *const ()) }
    };
}

const fn method(name: &'static CStr, meth: py::PyCFunction, flags: c_int, doc: *const i8) -> py::PyMethodDef {
    py::PyMethodDef { ml_name: name.as_ptr(), ml_meth: py::PyMethodDefPointer { PyCFunction: meth }, ml_flags: flags, ml_doc: doc }
}
const fn method_end() -> py::PyMethodDef {
    unsafe { std::mem::zeroed() } // sentinel
}
const fn member(name: &'static CStr, type_code: c_int, offset: isize, flags: c_int, doc: *const i8) -> py::PyMemberDef {
    py::PyMemberDef { name: name.as_ptr(), type_code, offset, flags, doc }
}
const fn member_end() -> py::PyMemberDef {
    py::PyMemberDef { name: null(), type_code: 0, offset: 0, flags: 0, doc: null() }
}
const fn getset(name: &'static CStr, get: Option<py::getter>, set: Option<py::setter>, doc: *const i8) -> py::PyGetSetDef {
    py::PyGetSetDef { name: name.as_ptr(), get, set, doc, closure: null_mut() }
}
const fn getset_end() -> py::PyGetSetDef {
    py::PyGetSetDef { name: null(), get: None, set: None, doc: null(), closure: null_mut() }
}
const fn slot(slot: c_int, pfunc: *mut c_void) -> py::PyType_Slot {
    py::PyType_Slot { slot, pfunc }
}
const fn spec(name: &'static CStr, basicsize: usize, itemsize: usize, flags: c_uint, slots: *mut py::PyType_Slot) -> py::PyType_Spec {
    py::PyType_Spec { name: name.as_ptr(), basicsize: basicsize as c_int, itemsize: itemsize as c_int, flags, slots }
}
''')
out.append('// ---- docstrings ----\n')
for n, t in docs.items():
    out.append(f'pub(crate) const {n}: &CStr = {rust_cstr(t)};')
out.append('')
for kind, name, rows in tables:
    out.append(f'pub(crate) static mut {name}: [{type_of[kind]}; {len(rows) + 1}] = [')
    for r in rows:
        out.append(f'    {fix(r)},')
    out.append(f'    {sentinel[kind]},')
    out.append('];\n')
for name, d in specs:
    nm = c_strings(d['name'])
    bs = d['basicsize'].strip()
    m = re.match(r'sizeof\((\w+)\)', bs)
    if m:
        bsr = f'size_of::<{"py" if m.group(1) == "PyObject" else "ffi"}::{m.group(1)}>()'
    else:
        m = re.match(r'offsetof\((\w+),\s*(\w+)\)', bs)
        bsr = f'offset_of!(ffi::{m.group(1)}, {m.group(2)})'
    isz = d.get('itemsize', '0').strip()
    m = re.match(r'sizeof\((.+)\)', isz)
    iszr = 'size_of::<*mut py::PyObject>()' if m and '*' in m.group(1) else ('0' if isz == '0' else f'size_of::<ffi::{m.group(1)}>()')
    fl = ' | '.join(f'(ffi::{p.strip()} as c_uint)' for p in d['flags'].replace('\n', ' ').split('|'))
    slots = d['slots'].strip().rstrip(',').strip()
    out.append(f'pub(crate) static mut {name}: py::PyType_Spec = spec({rust_cstr(nm)}, {bsr}, {iszr}, {fl}, (&raw mut {slots}).cast());\n')
print('\n'.join(out))
