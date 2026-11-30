#!/usr/bin/env python3
"""Print a C file with version/free-threading #if branches resolved for 3.14 GIL."""
import re, sys
VER = (3, 14)
def ev(cond):
    c = cond.strip()
    c = re.sub(r'NY_MASKED_VERSION_HEX', 'V', c)
    c = re.sub(r'Py_PACK_VERSION\((\d+),\s*(\d+)\)', r'(\1,\2)', c)
    c = c.replace('!defined(Py_GIL_DISABLED)', 'True').replace('defined(Py_GIL_DISABLED)', 'False')
    c = c.replace('&&', ' and ').replace('||', ' or ')
    c = re.sub(r'!(?!=)', ' not ', c)
    try:
        return bool(eval(c, {'V': VER, 'True': True, 'False': False}))
    except Exception:
        return None
stack = []  # entries: (known, active, taken)
out = []
for line in open(sys.argv[1]):
    s = line.strip()
    m = re.match(r'#\s*(if|ifdef|ifndef|elif|else|endif)\b(.*)', s)
    if m:
        d, rest = m.groups()
        if d in ('if', 'ifdef', 'ifndef'):
            cond = rest if d == 'if' else ('defined(%s)' % rest.strip() if d == 'ifdef' else '!defined(%s)' % rest.strip())
            v = ev(cond) if ('VERSION' in cond or 'Py_GIL_DISABLED' in cond) else None
            parent = all(a for _, a, _ in stack)
            if v is None:
                stack.append((False, True, False)); 
                if parent: out.append(line)
            else:
                stack.append((True, v, v))
            continue
        if d == 'elif':
            known, act, taken = stack[-1]
            if known:
                v = ev(rest)
                if v is None: v = False
                stack[-1] = (True, (not taken) and v, taken or v)
                continue
        if d == 'else':
            known, act, taken = stack[-1]
            if known:
                stack[-1] = (True, not taken, True); continue
        if d == 'endif':
            known, _, _ = stack.pop()
            if known: continue
        if all(a for _, a, _ in stack): out.append(line)
        continue
    if all(a for _, a, _ in stack):
        out.append(line)
sys.stdout.write(''.join(out))
