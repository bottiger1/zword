#!/usr/bin/env python3
"""Parse check: does zword's exported text parse as C for the types it shows?

Reads a `zword sweep-export` TSV (address, status, base64 text, JSON) and
runs a C compiler's syntax check (`clang -fsyntax-only`) on the text of each
complete row, preceded by a prelude that declares what the text uses but
does not define:

  - the fixed-width types, `bool`, the SSE/AVX vector types and intrinsics
    (`<immintrin.h>`), the C math functions and classification macros;
  - the register names (entry values) as variables, `xmm0`.. as `uint128_t`;
  - zword's helpers (`__float_from_bits`, `__insert32_into128_at0`,
    `__result_xmm0`, ...) by the type their name spells, any other `__name`
    as an unprototyped function returning `uint64_t`;
  - functions the row calls but does not define, with the return type the
    export's own header line for that function gives (else `uint64_t`), and
    no parameter list, so any arguments are accepted;
  - other names the row uses but does not declare (globals) as
    `extern uint64_t`.

Undeclared names are found by compiling once and reading the compiler's
"undeclared" errors; the row is then compiled again with them declared.
Qualified C++ names (`Class::method`, `ns::f<int>`, `~Class`) are display
names rather than C syntax: they are rewritten to plain identifiers first,
and the rows that needed it are counted.

The report: rows checked, rows that parse, and the error classes (the
compiler's message with names and types replaced by `X`), each with the
number of rows it occurs in and examples. Only errors count; warnings are
off. Standard library only.

    python3 -I tools/parse_check.py export.tsv [--cc "clang"] [--cflags "..."]
        [--llp64] [--no-shim] [--status complete] [--jobs N] [--limit N]
        [--samples N] [--json out.json] [--failures out.tsv]
    python3 -I tools/parse_check.py --self-test

With zig: `--cc "zig clang" --cflags "-nostdinc -isystem <zig>/lib/include"`.
"""

import argparse
import base64
import collections
import json
import os
import re
import shlex
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

PRELUDE = r"""
#define __MM_MALLOC_H 1
#define _MM_MALLOC_H_INCLUDED 1
#include <immintrin.h>
typedef unsigned char uint8_t;
typedef unsigned short uint16_t;
typedef unsigned int uint32_t;
typedef unsigned long long uint64_t;
typedef signed char int8_t;
typedef short int16_t;
typedef int int32_t;
typedef long long int64_t;
typedef unsigned __int128 uint128_t;
typedef __int128 int128_t;
typedef unsigned long long uintptr_t;
typedef unsigned long long flags_t;
typedef _Bool bool;
#define true 1
#define false 0
#define INT8_MIN (-128)
#define INT16_MIN (-32768)
#define INT32_MIN (-2147483647 - 1)
#define INT64_MIN (-9223372036854775807LL - 1)
#define INT128_MIN ((int128_t)((uint128_t)1 << 127))
#define __u128(hi, lo) ((((uint128_t)(uint64_t)(hi)) << 64) | (uint64_t)(lo))
#define islessgreater __builtin_islessgreater
#define isunordered __builtin_isunordered
#define isless __builtin_isless
#define islessequal __builtin_islessequal
#define isgreater __builtin_isgreater
#define isgreaterequal __builtin_isgreaterequal
#define isnan __builtin_isnan
#define isinf __builtin_isinf
#define signbit __builtin_signbit
extern uint64_t rax, rcx, rdx, rbx, rsp, rbp, rsi, rdi, r8, r9, r10, r11, r12, r13, r14, r15;
extern uint64_t rip, fs_base, gs_base, rflags, mxcsr, mxcsr_status, x87_control, x87_status;
extern uint32_t eax, ecx, edx, ebx, esp, ebp, esi, edi;
extern bool df;
extern flags_t flags;
extern uint128_t xmm0, xmm1, xmm2, xmm3, xmm4, xmm5, xmm6, xmm7, xmm8, xmm9, xmm10, xmm11, xmm12,
    xmm13, xmm14, xmm15;
extern long double st0, st1, st2, st3, st4, st5, st6, st7;
float __float_from_bits(uint32_t);
double __double_from_bits(uint64_t);
uint32_t __float_bits(float);
uint64_t __double_bits(double);
long double __long_double_from_bits(uint128_t);
uint128_t __long_double_bits(long double);
long double __result_st0(void);
void __trap(void);
"""

# C math functions the text may call, by name: (return type, parameters).
MATH = {}
for base, kind in (("", "double"), ("f", "float"), ("l", "long double")):
    for name in ("sqrt", "fabs", "floor", "ceil", "trunc", "round", "rint", "nearbyint", "roundeven", "sin",
                 "cos", "tan", "atan", "exp", "log", "log2", "log10", "asin", "acos"):
        MATH[name + base] = (kind, [kind])
    for name in ("fmod", "remainder", "fmin", "fmax", "atan2", "pow", "copysign"):
        MATH[name + base] = (kind, [kind, kind])
    MATH["fma" + base] = (kind, [kind, kind, kind])
for name, proto in MATH.items():
    PRELUDE += "%s %s(%s);\n" % (proto[0], name, ", ".join(proto[1]))

KEYWORDS = set("""auto break case char const continue default do double else enum extern float for
goto if inline int long register restrict return short signed sizeof static struct switch typedef
union unsigned void volatile while _Bool bool true false this""".split())

# Width words in helper names: `uintN_t` for N, `uint128_t` for 128.
def width_type(bits):
    bits = int(bits)
    if bits <= 8:
        return "uint8_t"
    if bits <= 16:
        return "uint16_t"
    if bits <= 32:
        return "uint32_t"
    if bits <= 64:
        return "uint64_t"
    return "uint128_t"


def helper_type(name):
    """The return type of a zword helper from its spelling."""
    m = re.match(r"__insert(\d+)_into(\d+)_at\d+$", name)
    if m:
        return width_type(m.group(2))
    m = re.match(r"__extract(\d+)_(\d+)_at\d+$", name)
    if m:
        return width_type(m.group(2))
    m = re.match(r"__result_(\w+)$", name)
    if m:
        reg = m.group(1)
        if re.match(r"xmm\d+$", reg):
            return "uint128_t"
        if re.match(r"st\d$", reg):
            return "long double"
        return "uint64_t"
    m = re.search(r"(\d+)$", name)
    if m and int(m.group(1)) in (8, 16, 32, 64, 128):
        return width_type(m.group(1))
    return "uint64_t"


ANONYMOUS = "`anonymous namespace'"


def plain(name):
    return "__qn_" + re.sub(r"\W", "_", name)


def _component_start(text, end):
    """Where the name component ending at `end` (exclusive) begins: an
    identifier with an optional `~`, template arguments `<...>` (nested,
    may hold spaces, commas, `*`, `&`, parentheses), or the MSVC
    anonymous namespace."""
    i = end
    if text.endswith(ANONYMOUS, 0, i):
        return i - len(ANONYMOUS)
    if i > 0 and text[i - 1] == ">":
        depth = 0
        while i > 0:
            i -= 1
            if text[i] == ">":
                depth += 1
            elif text[i] == "<":
                depth -= 1
                if depth == 0:
                    break
            elif text[i] in ";{}\n":
                return None
        if depth != 0:
            return None
    j = i
    while j > 0 and (text[j - 1].isalnum() or text[j - 1] == "_"):
        j -= 1
    if j == i:
        return None
    if j > 0 and text[j - 1] == "~":
        j -= 1
    return j


def _component_end(text, start):
    """Where the name component beginning at `start` ends (exclusive)."""
    if text.startswith(ANONYMOUS, start):
        return start + len(ANONYMOUS)
    i = start
    if i < len(text) and text[i] == "~":
        i += 1
    if text.startswith("operator", i):
        m = re.compile(r"operator\s*(?:\(\)|\[\]|new\[\]|delete\[\]|new|delete|[^\s\w(]+|\s+[\w ]+?(?=\())").match(text, i)
        if m:
            return m.end()
    j = i
    while j < len(text) and (text[j].isalnum() or text[j] == "_"):
        j += 1
    if j == i:
        return None
    if j < len(text) and text[j] == "<":
        depth = 0
        k = j
        while k < len(text):
            if text[k] == "<":
                depth += 1
            elif text[k] == ">":
                depth -= 1
                if depth == 0:
                    return k + 1
            elif text[k] in ";{}\n":
                return None
            k += 1
        return None
    return j


def rewrite_names(text):
    """`text` with qualified C++ names (`a::b`, `a<int>::~a`,
    `` `anonymous namespace'::f ``, `ns::operator==`) as plain identifiers,
    and whether any was rewritten. Only names outside comments followed by
    `(` (calls and function headers) are rewritten."""
    out = []
    at = 0
    changed = False
    i = 0
    n = len(text)
    while i < n:
        if text.startswith("/*", i):
            close = text.find("*/", i + 2)
            i = n if close < 0 else close + 2
            continue
        if text.startswith("//", i):
            close = text.find("\n", i)
            i = n if close < 0 else close
            continue
        if text[i] == '"':
            k = i + 1
            while k < n and text[k] != '"':
                k += 2 if text[k] == "\\" else 1
            i = k + 1
            continue
        if not text.startswith("::", i):
            i += 1
            continue
        start = _component_start(text, i)
        if start is None or start < at:
            i += 2
            continue
        end = i
        while text.startswith("::", end):
            after = _component_end(text, end + 2)
            if after is None:
                break
            end = after
        if end == i or not text[end:].lstrip(" ").startswith("("):
            i = max(end, i + 2)
            continue
        while start > 0 and text.startswith("::", start - 2):
            before = _component_start(text, start - 2)
            if before is None:
                break
            start = before
        out.append(text[at:start])
        out.append(plain(text[start:end]))
        at = i = end
        changed = True
    out.append(text[at:])
    return "".join(out), changed


# A function's first line: `<type> <name>(<params>) {` at column 0.
HEADER = re.compile(r"^((?:const )?(?:struct )?[A-Za-z_][\w ]*?\s*\**)\s*([A-Za-z_][\w:~<>,]*)\((.*)\) \{$", re.M)


BASIC = re.compile(r"^(?:const )?(?:void|bool|float|double|long double|u?int(?:8|16|32|64|128)_t"
                   r"|__m128[di]?|__m256[di]?|struct \w+)(?: ?\*)*$")


def return_types(rows):
    """Name -> return type, from the header lines of every row. Types
    spelled with names the prelude may not define (library typedefs) are
    left out: such a function is declared `uint64_t`."""
    types = {}
    for text in rows:
        text, _ = rewrite_names(text)
        for m in HEADER.finditer(text):
            kind = re.sub(r"/\*.*?\*/", "", m.group(1)).strip()
            kind = re.sub(r"\s*(\*+)", lambda star: " " + star.group(1), kind).strip()
            if BASIC.match(kind):
                types.setdefault(m.group(2), kind)
    return types


ERROR = re.compile(r"^<stdin>:(\d+):(\d+): error: (.*)$")
UNDECLARED = re.compile(
    r"(?:use of undeclared identifier|call to undeclared (?:library )?function) '([\w]+)'")


def declarations(names, text, types):
    lines = []
    for name in sorted(names):
        called = re.search(r"(?<![\w.>])" + re.escape(name) + r"\s*\(", text) is not None
        if called:
            if name.startswith("__"):
                kind = helper_type(name)
            else:
                kind = types.get(name, "uint64_t")
            lines.append("%s %s();" % (kind, name))
        elif re.search(r"(?<![\w.>])" + re.escape(name) + r"\s*\[", text):
            lines.append("extern uint64_t %s[];" % name)
        else:
            lines.append("extern uint64_t %s;" % name)
    return "\n".join(lines) + "\n"


def classify(message):
    """An error message with names, types and numbers replaced by X, and
    the compiler's fix-it hints left out."""
    m = re.sub(r"\(aka '[^']*'\)", "", message)
    m = re.sub(r"\(vector of \d+ '[^']*' values\)", "(vector)", m)
    m = re.sub(r"'[^']*'", "'X'", m)
    m = re.sub(r"; (?:take the address with|remove|dereference with) [&*]", "", m)
    m = re.sub(r"\b\d+\b", "N", m)
    return re.sub(r"\s+", " ", m).strip()


def family(kind, source):
    """A coarse group of an error class, for the summary."""
    if "(?)" in source and kind in ("expected expression", "expected 'X'"):
        return "notation: unknown arguments `(?)`"
    if kind == "expression is not assignable" and re.search(r"&\w+=", source):
        return "notation: effect outputs `&reg=v`"
    if "not a structure or union" in kind and re.search(r"\)\.\w+", source):
        return "notation: effect result fields `(...).reg`"
    if "(vector)" in kind or "vector type" in kind:
        return "vector types"
    if "indirection requires pointer operand" in kind or "called object type" in kind:
        return "call or load through an integer"
    if "-Wint-conversion" in kind or "-Wincompatible-pointer-types" in kind:
        return "integer/pointer types"
    if "-Wreturn-mismatch" in kind or "result type" in kind:
        return "return types"
    if "unknown type name" in kind:
        return "unknown type names"
    if "`" in source or "after top level declarator" in kind:
        return "C++ display names"
    return "other"


SHIM = os.path.join(os.path.dirname(os.path.abspath(__file__)), os.pardir, "benchmarks", "replay",
                    "native-replay", "shims", "zword_types.h")


class Checker:
    def __init__(self, cc, cflags, workdir, shim=None, llp64=False):
        self.base = shlex.split(cc) + [
            "-fsyntax-only", "-std=gnu17", "-target", "x86_64-linux-gnu", "-march=x86-64-v3",
            "-w", "-ferror-limit=0", "-fno-color-diagnostics", "-fno-caret-diagnostics",
        ] + shlex.split(cflags)
        header = os.path.join(workdir, "prelude.h")
        with open(header, "w") as out:
            if llp64:
                out.write("#define ZW_LLP64 1\n")
            out.write(PRELUDE)
            if shim:
                with open(shim) as types:
                    out.write(types.read())
        pch = header + ".pch"
        made = subprocess.run([a for a in self.base if a != "-fsyntax-only"]
                              + ["-x", "c-header", header, "-o", pch],
                              capture_output=True, text=True)
        if made.returncode == 0 and os.path.exists(pch):
            self.include = ["-include-pch", pch]
        else:
            self.include = ["-include", header]
        probe = self.compile("int f(void) { __m128 v = _mm_setzero_ps(); return (int)v[0]; }\n")
        if probe:
            raise SystemExit("the compiler cannot parse the prelude:\n" + "\n".join(
                "%s:%s: %s" % e for e in probe) + "\n" + (made.stderr or ""))

    def compile(self, source):
        run = subprocess.run(self.base + self.include + ["-x", "c", "-"], input=source,
                             capture_output=True, text=True)
        errors = []
        for line in run.stderr.splitlines():
            m = ERROR.match(line)
            if m:
                errors.append((int(m.group(1)), int(m.group(2)), m.group(3)))
        if run.returncode != 0 and not errors:
            errors.append((0, 0, (run.stderr.strip().splitlines() or ["compiler failed"])[-1]))
        return errors

    def check(self, text, types):
        """The errors of one row's text, as (line, message, source line);
        line numbers count from the row's first line."""
        declared = set()
        for _ in range(3):
            prefix = declarations(declared, text, types) if declared else ""
            source = prefix + text
            errors = self.compile(source)
            more = {m.group(1) for _, _, msg in errors for m in [UNDECLARED.search(msg)] if m}
            more -= declared
            if not more:
                break
            declared |= more
        skip = prefix.count("\n")
        lines = source.split("\n")
        return [(line - skip, msg, lines[line - 1].strip() if 0 < line <= len(lines) else "")
                for line, _, msg in errors]


def load(path, statuses):
    rows = []
    with open(path, encoding="utf-8", errors="replace") as handle:
        for line in handle:
            fields = line.rstrip("\n").split("\t")
            if len(fields) < 3:
                continue
            text = base64.b64decode(fields[2]).decode("utf-8", "replace")
            rows.append((fields[0], fields[1], text))
    return [row for row in rows if not statuses or row[1] in statuses], rows


def summarize(results, samples_per_class):
    """The report of a list of (address, renamed, errors)."""
    parsed = renamed_rows = notation_only = 0
    rows_by_class = collections.Counter()
    errors_by_class = collections.Counter()
    family_of = {}
    rows_by_family = collections.Counter()
    samples = collections.defaultdict(list)
    failures = []
    for address, renamed, errors in results:
        renamed_rows += renamed
        if not errors:
            parsed += 1
            continue
        seen = set()
        families = set()
        for line, message, source in errors:
            kind = classify(message)
            group = family(kind, source)
            families.add(group)
            key = (group, kind)
            errors_by_class[key] += 1
            family_of[key] = group
            if key not in seen:
                seen.add(key)
                rows_by_class[key] += 1
                if len(samples[key]) < samples_per_class:
                    samples[key].append({"address": address, "line": line, "message": message,
                                         "text": source[:300]})
            failures.append((address, group, kind, line, source))
        for group in families:
            rows_by_family[group] += 1
        notation_only += all(group.startswith("notation:") for group in families)
    return {
        "rows": len(results),
        "parsed": parsed,
        "failed": len(results) - parsed,
        "failed_only_on_notation": notation_only,
        "rows_with_qualified_names_rewritten": renamed_rows,
        "families": dict(rows_by_family.most_common()),
        "classes": [{"family": key[0], "class": key[1], "rows": rows_by_class[key],
                     "errors": errors_by_class[key], "samples": samples[key]}
                    for key, _ in rows_by_class.most_common()],
    }, failures


def self_test():
    """Checks of the parts that need no compiler."""
    cases = [
        ("x = ns::f<int, char*>(a);", "x = __qn_ns__f_int__char__(a);"),
        ("A::~A(this);", "__qn_A___A(this);"),
        ("`anonymous namespace'::g(1);", "__qn__anonymous_namespace___g(1);"),
        ("v = a::operator==(b, c);", "v = __qn_a__operator__(b, c);"),
        ("/* a::b(1) */ \"c::d(2)\" e::f;", "/* a::b(1) */ \"c::d(2)\" e::f;"),
    ]
    for text, want in cases:
        got, _ = rewrite_names(text)
        assert got == want, (text, got, want)
    assert classify("passing 'uint128_t' (aka 'unsigned __int128') to parameter of "
                    "incompatible type '__m128' (vector of 4 'float' values)") == (
        "passing 'X' to parameter of incompatible type 'X' (vector)")
    assert helper_type("__insert32_into128_at0") == "uint128_t"
    assert helper_type("__result_st0") == "long double"
    assert declarations({"g", "h", "t"}, "g(1); h[2] = t;", {"g": "float"}) == (
        "float g();\nextern uint64_t h[];\nextern uint64_t t;\n")
    assert return_types(["float A::f(uint32_t x) {\n}\n"]) == {"__qn_A__f": "float"}
    print("self-test passed")
    return 0


def main(argv=None):
    if argv is None:
        argv = sys.argv[1:]
    if argv == ["--self-test"]:
        return self_test()
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("tsv")
    parser.add_argument("--cc", default="clang")
    parser.add_argument("--cflags", default="")
    parser.add_argument("--llp64", action="store_true",
                        help="PE text: library type names by the Windows data model")
    parser.add_argument("--no-shim", action="store_true",
                        help="do not include the library type names (%s)" % os.path.normpath(SHIM))
    parser.add_argument("--jobs", type=int, default=os.cpu_count() or 1)
    parser.add_argument("--limit", type=int, default=0, help="check only the first N rows")
    parser.add_argument("--status", default="complete",
                        help="comma-separated statuses to check (empty: all)")
    parser.add_argument("--samples", type=int, default=3)
    parser.add_argument("--json", help="write the report as JSON here")
    parser.add_argument("--failures",
                        help="write address, family, class, line and text of each error here")
    args = parser.parse_args(argv)

    statuses = set(filter(None, args.status.split(",")))
    rows, everything = load(args.tsv, statuses)
    if args.limit:
        rows = rows[: args.limit]
    types = return_types(text for _, _, text in everything)
    shim = None if args.no_shim or not os.path.exists(SHIM) else SHIM

    with tempfile.TemporaryDirectory() as workdir:
        checker = Checker(args.cc, args.cflags, workdir, shim, args.llp64)

        def one(row):
            address, _, text = row
            text, renamed = rewrite_names(text)
            return address, renamed, checker.check(text, types)

        with ThreadPoolExecutor(max_workers=max(1, args.jobs)) as pool:
            results = list(pool.map(one, rows))

    report, failures = summarize(results, args.samples)
    total = report["rows"]
    share = 100.0 * report["parsed"] / total if total else 0.0
    print("rows checked %d, parse %d (%.2f%%), fail %d (%d only on zword notation); "
          "qualified names rewritten in %d rows"
          % (total, report["parsed"], share, report["failed"], report["failed_only_on_notation"],
             report["rows_with_qualified_names_rewritten"]))
    print("rows failing by family:")
    for group, count in report["families"].items():
        print("%7d  %s" % (count, group))
    print("classes:")
    for entry in report["classes"]:
        print("%7d rows %8d errors  [%s] %s" % (entry["rows"], entry["errors"], entry["family"],
                                                 entry["class"]))
        for sample in entry["samples"]:
            print("            %s:%d  %s" % (sample["address"], sample["line"], sample["text"][:160]))
    if args.json:
        with open(args.json, "w") as out:
            json.dump(report, out, indent=1)
    if args.failures:
        with open(args.failures, "w") as out:
            for address, group, kind, line, source in failures:
                out.write("%s\t%s\t%s\t%d\t%s\n" % (address, group, kind, line, source))
    return 0


if __name__ == "__main__":
    sys.exit(main())
