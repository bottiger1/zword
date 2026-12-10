#!/usr/bin/env python3
"""Random small C programs for the differential harness (difftest.py).

A program is a few functions over fixed-width integers, floats, doubles,
pointers into the argument buffers, local arrays and globals, with
arithmetic, comparisons, conversions, branches, bounded loops, switches and
calls to the functions defined before it. Every program is free of
undefined behaviour for every argument value, which the harness requires:

  * signed arithmetic is done in an unsigned type and converted back (a
    conversion, not an overflow); narrow operands are widened to 32 bits
    first, so promotion to int never overflows;
  * division and remainder exclude a zero divisor and MIN / -1, testing
    the operands' values after evaluating each once;
  * shift counts are masked below the width of the promoted operand, and
    only unsigned values are shifted left;
  * float-to-integer conversions are guarded by a range test that NaN fails
    (on the value, evaluated once);
  * array and pointer indices are masked into range (argument pointers have
    4 KiB on either side; local arrays are indexed through a pointer to
    their middle with indices that may be negative);
  * every variable is initialised where it is declared; loops are bounded
    by small masks and calls go only to earlier functions, outside loops.

The same seed always gives the same program.

    python3 -I gen.py --seed 7 --count 20 --out DIR
"""

import argparse
import os
import random

INTS = ["int8_t", "uint8_t", "int16_t", "uint16_t", "int32_t", "uint32_t", "int64_t", "uint64_t"]
FLOATS = ["float", "double"]
BITS = {"int8_t": 8, "uint8_t": 8, "int16_t": 16, "uint16_t": 16, "int32_t": 32, "uint32_t": 32, "int64_t": 64,
        "uint64_t": 64, "_Bool": 8}
SIGNED = {"int8_t", "int16_t", "int32_t", "int64_t"}
MINS = {"int8_t": "INT8_MIN", "int16_t": "INT16_MIN", "int32_t": "INT32_MIN", "int64_t": "INT64_MIN"}
PTRS = ["int32_t", "uint8_t", "int64_t", "double", "float", "uint16_t"]

INT_CONSTS = ["0", "1", "2", "3", "7", "8", "15", "16", "31", "100", "127", "128", "255", "256", "1000", "0x7fff",
              "0x8000", "0xffff", "0x7fffffff", "0x80000000", "0xffffffff", "0x123456789", "0x7fffffffffffffff",
              "0x8000000000000000", "0xffffffffffffffff", "0xdeadbeef", "0x55555555"]
FLOAT_CONSTS = ["0.0", "-0.0", "1.0", "-1.0", "0.5", "2.0", "3.0", "-2.5", "0.1", "100.0", "1e10", "-1e10",
                "2147483648.0", "4294967296.0", "1e300", "1e-300", "65536.0"]


def unsigned_of(t):
    return "uint64_t" if BITS[t] == 64 else "uint32_t"


class Fn:
    def __init__(self, name, ret, params):
        self.name, self.ret, self.params = name, ret, params


class Gen:
    def __init__(self, seed):
        self.r = random.Random(f"t1gen:{seed}")
        self.fns = []
        self.globals = []
        self.allow_calls = False
        self.mid_size = 0
        self.temps = 0

    def pick(self, xs):
        return self.r.choice(xs)

    # ------------------------------------------------------------ scope
    def vars_of(self, scope, kinds):
        return [n for n, t in scope if t in kinds]

    # ------------------------------------------------------- expressions
    def int_expr(self, t, scope, depth):
        """An expression of integer type t (evaluated without UB)."""
        r = self.r
        if depth <= 0 or r.random() < 0.25:
            return self.int_leaf(t, scope)
        k = r.randrange(16)
        u = unsigned_of(t)
        a = lambda: self.int_expr(t, scope, depth - 1)
        if k <= 2:
            op = self.pick(["+", "-", "*"])
            return f"({t})(({u})({a()}) {op} ({u})({a()}))"
        if k == 3:
            op = self.pick(["&", "|", "^"])
            return f"({t})(({a()}) {op} ({a()}))"
        if k == 4:
            return f"({t})(({u})({a()}) << (({a()}) & {BITS[u] - 1}))"
        if k == 5:
            w = 31 if BITS[t] < 64 else 63
            return f"({t})(({a()}) >> (({a()}) & {min(w, BITS[t] - 1)}))"
        if k == 6:
            # The operands are evaluated once (they may call functions that
            # write memory), then the guard tests the values.
            x, y = a(), a()
            tx, ty = self.temp(), self.temp()
            op = self.pick(['/', '%'])
            guard = f"{ty} == 0 || ({tx} == {MINS[t]} && {ty} == -1)" if t in SIGNED else f"{ty} == 0"
            return f"({{ {t} {tx} = ({x}); {t} {ty} = ({y}); ({t})({guard} ? {tx} : {tx} {op} {ty}); }})"
        if k == 7:
            return f"({t})(0u - ({u})({a()}))"
        if k == 8:
            return f"({t})~({a()})"
        if k == 9:
            return f"({t})({self.cond(scope, depth - 1)})"
        if k == 10:
            return f"(({self.cond(scope, depth - 1)}) ? ({a()}) : ({a()}))"
        if k == 11:
            # Conversion from a float, guarded by its range.
            f = self.pick(FLOATS)
            x = self.float_expr(f, scope, depth - 1)
            lo, hi = self.int_range(t)
            tx = self.temp()
            return (f"({{ {f} {tx} = ({x}); ({t})({tx} > {lo} && {tx} < {hi} ? ({t}){tx} : "
                    f"({t}){self.pick(INT_CONSTS)}); }})")
        if k == 12:
            o = self.pick(INTS)
            return f"({t})({self.int_expr(o, scope, depth - 1)})"
        if k == 13:
            # Division by a constant.
            c = self.pick(["3", "7", "10", "16", "1000", "-3", "-8"]) if t in SIGNED else \
                self.pick(["3", "7", "10", "16", "1000"])
            return f"({t})(({a()}) {self.pick(['/', '%'])} {c})"
        if k == 14:
            call = self.call_expr(scope, depth - 1, want=t)
            if call:
                return call
        return f"({t})(({u})({a()}) + ({u}){self.pick(INT_CONSTS)})"

    def temp(self):
        self.temps += 1
        return f"t{self.temps}"

    def int_range(self, t):
        if t in SIGNED:
            b = BITS[t]
            return f"{-(1 << (b - 1)) - 1}.0", f"{1 << (b - 1)}.0"
        return "-1.0", f"{1 << BITS[t]}.0"

    def int_leaf(self, t, scope):
        r = self.r
        names = self.vars_of(scope, INTS + ["_Bool"])
        x = r.random()
        if names and x < 0.6:
            return f"({t}){self.pick(names)}"
        if x < 0.75:
            ptrs = [(n, pt) for n, pt in scope if pt.endswith("*")]
            ints = [(n, pt) for n, pt in ptrs if pt[:-1].strip() in INTS]
            if ints:
                n, pt = self.pick(ints)
                return f"({t}){n}[{self.index(scope, n)}]"
        if x < 0.82 and self.globals:
            g = [n for n, gt in self.globals if gt in INTS]
            if g:
                return f"({t}){self.pick(g)}"
        return f"({t}){self.pick(INT_CONSTS)}"

    def index(self, scope, array=None):
        """An index that may be negative: within 16 elements either side of
        an argument pointer, within the array for `mid`."""
        names = self.vars_of(scope, INTS)
        v = self.pick(names) if names else str(self.r.randrange(64))
        size = self.mid_size if array == "mid" else 32
        return f"((int32_t)({v} & {size - 1}) - {size // 2})"

    def float_expr(self, f, scope, depth):
        r = self.r
        if depth <= 0 or r.random() < 0.25:
            return self.float_leaf(f, scope)
        k = r.randrange(9)
        a = lambda: self.float_expr(f, scope, depth - 1)
        if k <= 2:
            return f"(({a()}) {self.pick(['+', '-', '*', '/'])} ({a()}))"
        if k == 3:
            return f"-({a()})"
        if k == 4:
            fn = "__builtin_fabsf" if f == "float" else "__builtin_fabs"
            return f"{fn}({a()})"
        if k == 5:
            return f"({f})({self.int_expr(self.pick(INTS), scope, depth - 1)})"
        if k == 6:
            o = "double" if f == "float" else "float"
            return f"({f})({self.float_expr(o, scope, depth - 1)})"
        if k == 7:
            return f"(({self.cond(scope, depth - 1)}) ? ({a()}) : ({a()}))"
        call = self.call_expr(scope, depth - 1, want=f)
        return call or f"(({a()}) * {self.pick(FLOAT_CONSTS)})"

    def float_leaf(self, f, scope):
        names = self.vars_of(scope, FLOATS)
        x = self.r.random()
        if names and x < 0.6:
            return f"({f}){self.pick(names)}"
        if x < 0.75:
            ptrs = [n for n, pt in scope if pt.endswith("*") and pt[:-1].strip() in FLOATS]
            if ptrs:
                n = self.pick(ptrs)
                return f"({f}){n}[{self.index(scope, n)}]"
        if x < 0.82 and self.globals:
            g = [n for n, gt in self.globals if gt in FLOATS]
            if g:
                return f"({f}){self.pick(g)}"
        c = self.pick(FLOAT_CONSTS)
        return f"({c}f)" if f == "float" and "e" not in c else f"({f}){c}"

    def cond(self, scope, depth):
        r = self.r
        k = r.randrange(7)
        if k <= 2 or depth <= 0:
            t = self.pick(INTS)
            op = self.pick(["<", "<=", ">", ">=", "==", "!="])
            return f"({self.int_expr(t, scope, depth - 1)}) {op} ({self.int_expr(t, scope, depth - 1)})"
        if k <= 4:
            f = self.pick(FLOATS)
            x, y = self.float_expr(f, scope, depth - 1), self.float_expr(f, scope, depth - 1)
            form = r.randrange(5)
            op = self.pick(["<", "<=", ">", ">=", "==", "!="])
            if form == 0:
                return f"!(({x}) {op} ({y}))"
            if form == 1:
                return f"!(({x}) < ({y})) && !(({x}) > ({y}))"
            if form == 2:
                return f"({x}) != ({x})"
            return f"({x}) {op} ({y})"
        if k == 5:
            return f"({self.cond(scope, depth - 1)}) && ({self.cond(scope, depth - 1)})"
        return f"({self.cond(scope, depth - 1)}) || ({self.cond(scope, depth - 1)})"

    def call_expr(self, scope, depth, want):
        """A call to an earlier function returning `want` (or convertible)."""
        if not self.allow_calls or not self.fns:
            return None
        cands = [f for f in self.fns if f.ret == want]
        if not cands:
            return None
        f = self.pick(cands)
        args = []
        for pt in f.params:
            if pt.endswith("*"):
                # Only argument pointers: the callee indexes 16 elements either side.
                ptrs = [n for n, t in scope if t == pt and n.startswith("p")]
                if not ptrs:
                    return None
                args.append(self.pick(ptrs))
            elif pt in FLOATS:
                args.append(self.float_expr(pt, scope, min(depth, 1)))
            else:
                args.append(f"({pt})({self.int_expr(pt if pt != '_Bool' else 'uint8_t', scope, min(depth, 1))})")
        return f"{f.name}({', '.join(args)})"

    # -------------------------------------------------------- statements
    def expr_of(self, t, scope, depth):
        if t in FLOATS:
            return self.float_expr(t, scope, depth)
        if t == "_Bool":
            return f"(_Bool)({self.cond(scope, depth)})"
        return self.int_expr(t, scope, depth)

    def stmts(self, scope, locals_, ret, n, depth, out, ind):
        for _ in range(n):
            self.stmt(scope, locals_, ret, depth, out, ind)

    def stmt(self, scope, locals_, ret, depth, out, ind):
        r = self.r
        sp = "    " * ind
        k = r.randrange(12)
        assignable = [(n, t) for n, t in locals_]
        if k <= 3 and assignable:
            n, t = self.pick(assignable)
            out.append(f"{sp}{n} = {self.expr_of(t, scope, 3)};")
        elif k == 4:
            ptrs = [(n, t) for n, t in scope if t.endswith("*")]
            if ptrs:
                n, t = self.pick(ptrs)
                et = t[:-1].strip()
                out.append(f"{sp}{n}[{self.index(scope, n)}] = {self.expr_of(et, scope, 2)};")
        elif k == 5 and self.globals:
            g, gt = self.pick(self.globals)
            out.append(f"{sp}{g} = {self.expr_of(gt, scope, 2)};")
        elif k == 6 and depth > 0:
            out.append(f"{sp}if ({self.cond(scope, 2)}) {{")
            self.stmts(scope, locals_, ret, r.randrange(1, 3), depth - 1, out, ind + 1)
            if r.random() < 0.5:
                out.append(f"{sp}}} else {{")
                self.stmts(scope, locals_, ret, r.randrange(1, 3), depth - 1, out, ind + 1)
            out.append(f"{sp}}}")
        elif k == 7 and depth > 0:
            i = f"i{ind}"
            saved = self.allow_calls
            self.allow_calls = False
            bound = self.int_expr("uint32_t", scope, 1)
            out.append(f"{sp}for (int32_t {i} = 0; {i} < (int32_t)(({bound}) & 7); {i}++) {{")
            self.stmts(scope + [(i, "int32_t")], locals_, ret, r.randrange(1, 3), depth - 1, out, ind + 1)
            self.allow_calls = saved
            out.append(f"{sp}}}")
        elif k == 8 and depth > 0:
            out.append(f"{sp}switch ((uint32_t)({self.int_expr('uint32_t', scope, 2)}) & 7) {{")
            for case in sorted(r.sample(range(8), r.randrange(2, 6))):
                out.append(f"{sp}case {case}:")
                self.stmts(scope, locals_, ret, 1, depth - 1, out, ind + 1)
                if r.random() < 0.8:
                    out.append(f"{sp}    break;")
            out.append(f"{sp}default:")
            self.stmts(scope, locals_, ret, 1, depth - 1, out, ind + 1)
            out.append(f"{sp}    break;")
            out.append(f"{sp}}}")
        elif k == 9 and ret != "void":
            out.append(f"{sp}if ({self.cond(scope, 2)}) return {self.expr_of(ret, scope, 2)};")
        elif k == 10:
            n, t = (self.pick(assignable) if assignable else (None, None))
            if n and t in INTS:
                u = unsigned_of(t)
                out.append(f"{sp}{n} = ({t})(({u}){n} + ({u})({self.int_expr(t, scope, 2)}));")
        elif assignable:
            n, t = self.pick(assignable)
            out.append(f"{sp}{n} = {self.expr_of(t, scope, 2)};")

    # --------------------------------------------------------- functions
    def function(self, index):
        r = self.r
        nparams = r.randrange(1, 6)
        params = []
        for _ in range(nparams):
            x = r.random()
            if x < 0.5:
                params.append(self.pick(INTS))
            elif x < 0.75:
                params.append(self.pick(FLOATS))
            elif x < 0.8:
                params.append("_Bool")
            else:
                params.append(self.pick(PTRS) + " *")
        rets = INTS + FLOATS + ["_Bool"] + (["void"] if any(p.endswith("*") for p in params) else [])
        ret = self.pick(rets)
        name = f"f{index}"
        scope = [(f"p{i}", t) for i, t in enumerate(params)]
        locals_ = []
        out = []
        for i in range(r.randrange(1, 4)):
            t = self.pick(INTS + FLOATS)
            n = f"v{i}"
            init = self.expr_of(t, scope, 2)
            out.append(f"    {t} {n} = {init};")
            locals_.append((n, t))
            scope.append((n, t))
        if r.random() < 0.4:
            et = self.pick(["int32_t", "uint8_t", "int64_t", "double"])
            size = self.pick([8, 16, 32])
            out.append(f"    {et} arr[{size}];")
            out.append(f"    for (int32_t k = 0; k < {size}; k++) arr[k] = ({et})(k * 3 + 1);")
            # Indices through a pointer to the middle may be negative.
            out.append(f"    {et} *mid = arr + {size // 2};")
            scope.append(("mid", f"{et} *"))
            self.mid_size = size
        self.allow_calls = True
        self.stmts(scope, locals_, ret, r.randrange(2, 7), 2, out, 1)
        if ret != "void":
            parts = [n for n, t in locals_]
            if parts:
                out.append(f"    return {self.combine(ret, parts, locals_)};")
            else:
                out.append(f"    return {self.expr_of(ret, scope, 2)};")
        ptxt = ", ".join(f"{t}{'' if t.endswith('*') else ' '}p{i}" for i, t in enumerate(params))
        ptxt = ptxt.replace("* p", "*p")
        head = f"T1 {ret} {name}({ptxt}) {{"
        fn = Fn(name, ret, [t.replace(" *", "*").strip() if t.endswith("*") else t for t in params])
        fn.params = params
        self.fns.append(fn)
        return [head] + out + ["}"]

    def combine(self, ret, parts, locals_):
        types = dict(locals_)
        if ret in FLOATS:
            terms = [f"({ret}){p}" for p in parts]
            return " + ".join(terms)
        if ret == "_Bool":
            return " || ".join(f"({p} != 0)" for p in parts)
        u = unsigned_of(ret)
        terms = []
        for p in parts:
            t = types[p]
            if t in FLOATS:
                lo, hi = self.int_range(ret)
                terms.append(f"(({p}) > {lo} && ({p}) < {hi} ? ({u})({ret})({p}) : ({u})7)")
            else:
                terms.append(f"({u}){p}")
        return f"({ret})({' + '.join(terms)})"

    def program(self):
        r = self.r
        out = ["#include \"t1corpus.h\""]
        for i in range(r.randrange(0, 3)):
            t = self.pick(INTS + FLOATS)
            n = f"g{i}"
            init = self.pick(FLOAT_CONSTS) if t in FLOATS else self.pick(INT_CONSTS[:12])
            out.append(f"{t} {n} = ({t}){init};")
            self.globals.append((n, t))
        for i in range(r.randrange(2, 6)):
            out += self.function(i)
        return "\n".join(out) + "\n"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--count", type=int, default=1)
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    for s in range(a.seed, a.seed + a.count):
        with open(os.path.join(a.out, f"gen{s:05d}.c"), "w") as fh:
            fh.write(Gen(s).program())


if __name__ == "__main__":
    main()
