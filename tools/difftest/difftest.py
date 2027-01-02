#!/usr/bin/env python3
"""Differential testing of zword's decompiled text against the machine code.

Each corpus unit is a C file of small functions (hand-written edge-case
families in corpus/, or programs from gen.py). The harness compiles it with
zig cc (clang) for x86_64-linux and x86_64-windows at several optimisation
levels, decompiles every function with zword, and runs, on the same inputs
(an edge walk in which every parameter takes every value of its edge list,
then --inputs seeded random ones):

  * the function's own machine code, natively (the PE image is mapped and
    called with the Microsoft x64 convention, so no Wine is needed);
  * zword's text of it, compiled as C (include/zword.h gives the intrinsic
    families meaning, t1dec.h the rest) behind a wrapper that has the
    function's real prototype, so arguments reach the text's parameters by
    the registers and stack slots they arrive in;
  * optionally zword's emulator (`zword emulate`), which runs zword's lifted
    IR: a disagreement there and not in the text points at the lifter.

Every input on which the text's result (return value at the prototype's
width, every byte of the argument buffers and of the image's writable
memory) differs from the machine code's is a finding; so is a zword.h
arithmetic stop (a zero or overflowing divisor the text computed) where the
code ran. A text that cannot be run, stops on every input, or returns
nothing on a path is a limit. Findings are written as JSON lines with the
unit, target, function, the input, both results and the text, and
summarised per category.

Commands:

  difftest.py run UNIT.c... --out DIR [--targets linux,windows] [--opts O0,O1,O2,O2fm]
      [--inputs N] [--seed S] [--emulate N] [--jobs J] [--zword BIN]
  difftest.py gen --seed S --count N --out DIR      random programs (gen.py)
  difftest.py long --out DIR [--seeds A-B] [...]    corpus + generated programs,
      O0, O1, O2 and O1/O2 with -ffast-math ("fm"), both targets
  difftest.py fast [--update] [--readable] [--zword BIN]   the checked-in fixture images
      against tests/fixtures/difftest/known.txt, or with --readable their `--readable` texts
      against known-readable.txt (tests/differential.rs)
  difftest.py fixtures                              rebuild the fixture images

A fixture marked `/* t1-gcc */` is also built by GCC (levels gO0-gO2), one
marked `/* t1-plt */` also as an ELF shared object at the fixed base, whose
calls to its own exported functions go through the PLT (sO0-sO2), and one
marked `/* t1-raw */` runs in `fast --raw` (T1_SYSV_RAW=1).

Output of run and long: DIR/summary.json (counts), DIR/findings.jsonl (one
record per function and category: unit, target, opt, function, category,
detail with both results, the first differing input, the text, whether the
text is partial, and how many inputs differed) and DIR/limits.jsonl (texts
the harness could not run, and why). The unit, the target and the level
rebuild the image; `run UNIT --targets T --opts O --inputs N --seed S`
repeats a finding.

Needs: zig (0.17) on PATH (or ZIG=/path/zig), x86-64 Linux. Standard library
only. Run with `python3 -I`.
"""

import argparse
import concurrent.futures as cf
import glob
import hashlib
import json
import os
import random
import re
import shutil
import signal
import struct
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
REPLAY = os.path.join(REPO, "benchmarks", "replay", "native-replay")
sys.path.insert(0, REPLAY)
sys.path.insert(0, HERE)
if sys.version_info < (3, 12):
    sys.exit("difftest.py needs python 3.12 or later (the replay's translate.py does)")
import translate as zt  # noqa: E402  (the replay's zword dialect rules)

FIXTURES = os.path.join(REPO, "tests", "fixtures", "difftest")
INNER_JOBS = int(os.environ.get("T1_INNER_JOBS", "1"))
KEEP = False
# Seconds for one compile, link, import or decompile, and for one image's
# runner (every function and input of the image).
TOOL_TIMEOUT = 300
RUNNER_TIMEOUT = int(os.environ.get("T1_RUNNER_TIMEOUT", "1800"))
NO_NAN = "compares assume no NaN operands"
# The types layer's assumption that System V callers extend narrow integer
# arguments to 32 bits: the harness gives every such argument extended
# (`narrow_word`), so a text resting on it runs where it holds, and the
# outcome counts the note `assumes_extended_arguments`.
EXTENDED_ARGUMENTS = "callers extend integer arguments narrower than 32 bits to 32 bits"
# The unextended System V pass (`fast --raw`, T1_SYSV_RAW=1): narrow
# arguments arrive with A5 in every byte above their type, as Microsoft x64
# ones do, so a text resting on the extension without saying so mismatches;
# one that carries the clause records the limit `assumed_extension`.
RAW_SYSV = os.environ.get("T1_SYSV_RAW") == "1"
# zword.h stops that a value the text computed causes.
ARITHMETIC_STOPS = {"divide by zero", "divide overflow"}
ELF_BASE = 0x30000000

def run(cmd, timeout, **kw):
    """subprocess.run with a timeout that also ends the process's children
    (the runner forks one per function): the whole session is killed."""
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                            errors="replace", start_new_session=True, **kw)
    try:
        out, err = proc.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        os.killpg(proc.pid, signal.SIGKILL)
        out, err = proc.communicate()
        return subprocess.CompletedProcess(cmd, -9, out or "", (err or "") + f"\ntimed out after {timeout} s")
    return subprocess.CompletedProcess(cmd, proc.returncode, out, err)


# ------------------------------------------------------------------ types
INT_TYPES = {
    "_Bool": (8, False), "bool": (8, False),
    "int8_t": (8, True), "uint8_t": (8, False), "int16_t": (16, True), "uint16_t": (16, False),
    "int32_t": (32, True), "uint32_t": (32, False), "int64_t": (64, True), "uint64_t": (64, False),
}
FLOAT_TYPES = {"float": "f", "double": "d"}


class CType:
    """A parameter or return type of a corpus prototype."""

    def __init__(self, text):
        self.text = " ".join(text.replace("*", " * ").split()).replace(" *", "*")
        t = self.text.replace("const ", "").strip()
        self.pointer = t.endswith("*")
        base = t.rstrip("*").strip()
        if self.pointer:
            self.kind, self.bits, self.signed = "p", 64, False
        elif base == "void":
            self.kind, self.bits, self.signed = "v", 0, False
        elif base in PAIR_STRUCTS:
            # A structure System V returns in two registers.
            self.kind, self.bits, self.signed = "s", 128, False
        elif base in FLOAT_TYPES:
            self.kind, self.bits, self.signed = FLOAT_TYPES[base], 32 if base == "float" else 64, False
        elif base in INT_TYPES:
            self.kind = "b" if base in ("_Bool", "bool") else "i"
            self.bits, self.signed = INT_TYPES[base]
        else:
            raise ValueError(f"unsupported type {text!r}")
        self.base = base

    @property
    def floating(self):
        return self.kind in ("f", "d")

    def c(self):
        """The type as the generated table spells it (pointers as void *)."""
        return "void *" if self.pointer else ("_Bool" if self.kind == "b" else self.base)


class Proto:
    def __init__(self, name, ret, params, line):
        self.name, self.ret, self.params, self.line = name, ret, params, line


PROTO = re.compile(r"^(?:T1_NOINLINE\s+)?T1\s+((?:const\s+)?[A-Za-z_]\w*(?:\s*\*+)?)\s*\b([A-Za-z_]\w*)\s*\(([^()]*)\)\s*\{",
                   re.M)


# Structures a unit returns in two registers (System V), declared by
# `/* t1-pair NAME REG:BITS REG:BITS */` beside `typedef struct {...} NAME;`
# (or `typedef __int128 NAME;`):
# the register of each eightbyte and the bits of it the ABI defines.
# NAME -> ((reg, bits), (reg, bits), typedef).
PAIR_STRUCTS = {}
PAIR_DIRECTIVE = re.compile(r"/\*\s*t1-pair\s+(\w+)\s+(\w+):(\d+)\s+(\w+):(\d+)\s*\*/")


def pair_structs(source):
    """Records the two-register structures a unit declares; their names."""
    names = []
    for m in PAIR_DIRECTIVE.finditer(source):
        name = m.group(1)
        td = re.search(r"typedef\s+(?:struct\s*\{[^{}]*\}|(?:unsigned\s+)?__int128)\s*" + name + r"\s*;",
                       source)
        if not td:
            raise ValueError(f"t1-pair {name}: no typedef")
        PAIR_STRUCTS[name] = ((m.group(2), int(m.group(3))), (m.group(4), int(m.group(5))), td.group(0))
        names.append(name)
    return names


def prototypes(source):
    """The tested functions of a unit: definitions whose line starts with
    `T1 ` (the export macro of t1corpus.h), in source order."""
    pair_structs(source)
    out = []
    for m in PROTO.finditer(source):
        n = source.count("\n", 0, m.start()) + 1
        params = []
        plist = m.group(3).strip()
        if plist and plist != "void":
            for p in plist.split(","):
                p = p.strip()
                pm = re.match(r"^(.*?)([A-Za-z_]\w*)$", p)
                params.append(CType(pm.group(1)))
        out.append(Proto(m.group(2), CType(m.group(1)), params, n))
    return out


# --------------------------------------------------------------- the ABIs
SYSV_INT = ["rdi", "rsi", "rdx", "rcx", "r8", "r9"]
MS_INT = ["rcx", "rdx", "r8", "r9"]
GPR = ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"]


def places(proto, target):
    """Where each parameter arrives: ("gpr", name), ("xmm", n) or ("stack",
    offset from the entry stack pointer)."""
    out = []
    if target == "linux":
        ni = nf = 0
        stack = 8
        for p in proto.params:
            if p.floating and nf < 8:
                out.append(("xmm", nf))
                nf += 1
            elif not p.floating and ni < 6:
                out.append(("gpr", SYSV_INT[ni]))
                ni += 1
            else:
                out.append(("stack", stack))
                stack += 8
    else:
        for i, p in enumerate(proto.params):
            if i < 4:
                out.append(("xmm", i) if p.floating else ("gpr", MS_INT[i]))
            else:
                out.append(("stack", 0x28 + 8 * (i - 4)))
    return out


# ------------------------------------------------------------------ inputs
def mix(state):
    state = (state + 0x9E3779B97F4A7C15) & 0xFFFFFFFFFFFFFFFF
    z = state
    z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & 0xFFFFFFFFFFFFFFFF
    z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & 0xFFFFFFFFFFFFFFFF
    return state, z ^ (z >> 31)


EDGE_DOUBLES = [
    0x0000000000000000, 0x8000000000000000, 0x3FF0000000000000, 0xBFF0000000000000,
    0x3FE0000000000000, 0xC004000000000000, 0x41E0000000000000, 0xC1E0000000200000,
    0x41F0000000000000, 0x43E0000000000000, 0x43F0000000000000, 0x7FF0000000000000,
    0xFFF0000000000000, 0x7FF8000000000000, 0xFFF8000000000000, 0x0000000000000001,
    0x7FEFFFFFFFFFFFFF, 0x3FDFFFFFFFFFFFFF, 0x4202A05F20000000, 0xC202A05F20000000,
]
EDGE_FLOATS = [
    0x00000000, 0x80000000, 0x3F800000, 0xBF800000, 0x3F000000, 0xC0200000, 0x4F000000, 0xCF000001,
    0x4F800000, 0x5F000000, 0x5F800000, 0x7F800000, 0xFF800000, 0x7FC00000, 0xFFC00000, 0x00000001,
    0x7F7FFFFF, 0x3EFFFFFF, 0x501502F9, 0xD01502F9,
]


def finite_double(w):
    """1.0 in place of an infinity or a NaN (the finite fills, kind | 8)."""
    return 0x3FF0000000000000 if (w >> 52) & 0x7FF == 0x7FF else w


def finite_float(w):
    return 0x3F800000 if (w >> 23) & 0xFF == 0xFF else w


def fill(kind, seed, slot, n):
    """The bytes t1.h's t1_fill writes (must stay identical). Kind | 8: the
    same with infinities and NaNs replaced by 1.0."""
    finite, kind = bool(kind & 8), kind & 7
    state = (seed * 31 + slot + 1) & 0xFFFFFFFFFFFFFFFF
    out = bytearray()
    for _ in range(n // 8):
        state, r = mix(state)
        if kind == 1:
            lo = (((r & 0xFFFFFFFF) % 33) - 16) & 0xFFFFFFFF
            hi = (((r >> 32) % 33) - 16) & 0xFFFFFFFF
            w = lo | (hi << 32)
        elif kind == 2:
            w = r
        elif kind == 3:
            if (r >> 60) & 1:
                w = struct.unpack("<Q", struct.pack("<d", (((r >> 8) & 0xFFFF) - 32768) / 16.0))[0]
            else:
                w = EDGE_DOUBLES[(r & 0xFFFF) % len(EDGE_DOUBLES)]
        elif kind == 4:
            w = EDGE_FLOATS[(r & 0xFFFF) % len(EDGE_FLOATS)] | (EDGE_FLOATS[((r >> 16) & 0xFFFF) % len(EDGE_FLOATS)] << 32)
        else:
            w = 0
        if finite and kind == 3:
            w = finite_double(w)
        elif finite and kind == 4:
            w = finite_float(w & 0xFFFFFFFF) | (finite_float(w >> 32) << 32)
        out += struct.pack("<Q", w)
    return bytes(out)


BUF_BASE, BUF_SIZE, BUF_STRIDE, BUF_COUNT = 0x3E00000000, 0x2000, 0x4000, 4


def buf_addr(slot, offset=0x1000):
    return BUF_BASE + slot * BUF_STRIDE + offset


def int_edges(bits, signed):
    m = (1 << bits) - 1
    vals = [0, 1, m, 2, 3, 7, 8, 15, 16, 31, 32, 33, 63, 64, 100, 0x7F, 0x80, 0xFF, 0x100, 0x7FFF, 0x8000,
            0xFFFF, 0x10000, 0x7FFFFFFF, 0x80000000, 0xFFFFFFFF, 1 << 32, 0x7FFFFFFFFFFFFFFF, 1 << 63,
            m - 1, (-2) & m, (-7) & m, (-8) & m, (-100) & m, 1 << (bits - 1), (1 << (bits - 1)) - 1,
            (1 << (bits - 1)) + 1]
    out = []
    for v in vals:
        v &= m
        if v not in out:
            out.append(v)
    return out


def as_word(value, t):
    """An argument value as the 64-bit word the table stores: integers
    sign-extended by their type, floats as their bits."""
    if t.kind in ("f", "d", "p"):
        return value
    m = (1 << t.bits) - 1
    value &= m
    if t.signed and value >> (t.bits - 1):
        value |= ~m & 0xFFFFFFFFFFFFFFFF
    return value


def edge_walk(proto):
    """The number of edge vectors: enough for every parameter to take every
    value of its edge list (and every pointer layout and fill kind)."""
    lens = [len(edge_list(p)) for p in proto.params if p.kind != "p"]
    return max(lens + [8])


def edge_list(p):
    if p.kind == "f":
        return EDGE_FLOATS
    if p.kind == "d":
        return EDGE_DOUBLES
    if p.kind == "b":
        return [0, 1]
    if p.kind == "p":
        return None
    return int_edges(p.bits, p.signed)


def make_inputs(proto, count, seed, finite=False):
    """Input vectors: the edge walk, then `count` seeded random ones. In the
    edge walk every parameter takes every value of its edge list (NaN, the
    infinities, +-0, the integer limits, 0 as a divisor, ...), each list
    started at its own offset so the parameters meet in different pairs.
    Each vector is the argument words, the fill kind and the fill seed of the
    buffers. Finite: no infinity or NaN in a floating-point argument or fill
    (for a text that assumes compares see no NaN)."""
    rng = random.Random(f"t1:{seed}:{proto.name}")
    edges = [edge_list(p) for p in proto.params]
    pointers = [i for i, p in enumerate(proto.params) if p.kind == "p"]
    nedge = edge_walk(proto)
    out = []
    for k in range(nedge + count):
        args = []
        edge = k < nedge
        # Pointer layout: distinct buffers, or all in one (aliasing), or
        # overlapping by a few bytes.
        layout = k % 4
        for i, p in enumerate(proto.params):
            if p.kind == "p":
                j = pointers.index(i)
                if layout == 1:
                    args.append(buf_addr(0))
                elif layout == 2:
                    args.append(buf_addr(0, 0x1000 + 8 * j))
                else:
                    args.append(buf_addr(j % BUF_COUNT))
                continue
            if edge:
                lst = edges[i]
                v = lst[(k + 7 * i) % len(lst)]
            elif p.kind == "f":
                v = rng.choice(EDGE_FLOATS) if rng.random() < 0.3 else \
                    struct.unpack("<I", struct.pack("<f", rng.uniform(-1e4, 1e4)))[0] if rng.random() < 0.7 \
                    else rng.getrandbits(32)
            elif p.kind == "d":
                v = rng.choice(EDGE_DOUBLES) if rng.random() < 0.3 else \
                    struct.unpack("<Q", struct.pack("<d", rng.uniform(-1e6, 1e6)))[0] if rng.random() < 0.7 \
                    else rng.getrandbits(64)
            elif p.kind == "b":
                v = rng.getrandbits(1)
            else:
                r = rng.random()
                v = rng.choice(edges[i]) if r < 0.3 else rng.randrange(-300, 300) if r < 0.6 else rng.getrandbits(p.bits)
            if finite and p.kind == "f":
                v = finite_float(v)
            elif finite and p.kind == "d":
                v = finite_double(v)
            args.append(as_word(v, p))
        out.append(args + [(k % 5) | (8 if finite else 0), rng.getrandbits(32)])
    return out


# ------------------------------------------------------------------ images
def zig():
    return os.environ.get("ZIG", "zig")


# A unit whose texts are read with its types: the C between these markers
# declares them. Its Linux images carry DWARF and its Windows images come
# with a PDB, which zword loads (`types-load`) before it decompiles, and the
# harness compiles each text with the declarations, as a reader of the text
# has them.
UNIT_TYPES = re.compile(r"/\* t1-types \*/(.*?)/\* t1-types-end \*/", re.S)


def unit_types(source, target):
    """The type declarations of a typed unit; None for an untyped one."""
    m = UNIT_TYPES.search(source)
    return m.group(1).strip() if m else None


def zig_lib():
    """zig's library directory (beside the binary), which debug information
    names."""
    return os.path.join(os.path.dirname(os.path.realpath(shutil.which(zig()) or zig())), "lib")


def gcc_opt(opt):
    """A `gO1`-style level: the unit compiled by GCC (ELF only), linked as
    the others."""
    return opt.startswith("g")


def shared_opt(opt):
    """An `sO1`-style level: the unit linked as an ELF shared object at the
    fixed base, so its calls to its own exported functions go through the
    PLT."""
    return opt.startswith("s")


def cflags(target, opt, types=False):
    level, fastmath = (opt[:-2], True) if opt.endswith("fm") else (opt, False)
    level = level[1:] if gcc_opt(level) or shared_opt(level) else level
    # No debug information but for a typed unit: the text is from the
    # machine code alone, and the images name no build paths.
    debug = ["-g", f"-fdebug-prefix-map={REPO}=.", f"-fdebug-prefix-map={zig_lib()}=zig"] if types else ["-g0"]
    flags = [f"-{level}", *debug, "-fno-sanitize=all", "-fno-stack-protector", "-fno-math-errno"]
    if target == "linux":
        flags.append("-fPIC")
    if fastmath:
        flags.append("-ffast-math")
    return flags


def build_image(unit, target, opt, out):
    """Compiles a unit into a test image; returns (path, None) or (None, error)."""
    types = unit_types(open(unit).read(), target) is not None
    rt = os.path.join(HERE, "imagert.c")
    inc = ["-I", os.path.join(HERE, "corpus")]
    if target == "linux":
        path = out + ".elf"
        cmd = [zig(), "cc", "-target", "x86_64-linux-gnu", *cflags(target, opt, types), *inc, "-nostdlib", "-static",
               "-no-pie", "-Wl,-e,0", "-Wl,--no-gc-sections", f"-Wl,--image-base={ELF_BASE:#x}", "-o", path, unit,
               "-x", "c", rt, "-ffreestanding", "-fno-builtin"]
    else:
        path = out + ".dll"
        cmd = [zig(), "cc", "-target", "x86_64-windows-gnu", *cflags(target, opt, types), *inc, "-shared", "-nostdlib",
               "-Wl,--entry=t1_entry", "-Wl,--export-all-symbols", "-o", path, unit, "-x", "c", rt,
               "-ffreestanding", "-fno-builtin"]
    if shared_opt(opt):
        if target != "linux":
            return None, "shared-object images are ELF only"
        return build_shared(unit, opt, out, types, rt, inc)
    if gcc_opt(opt):
        if target != "linux":
            return None, "GCC images are ELF only"
        unit_obj = out + ".unit.o"
        r = run([os.environ.get("GCC", "gcc"), *cflags(target, opt, types), *inc, "-c", "-o", unit_obj, unit],
                TOOL_TIMEOUT)
        if r.returncode:
            return None, r.stderr[-2000:]
        cmd[cmd.index(unit)] = unit_obj
    # The runtime file must not get the unit's builtins rules: compile it apart.
    if target == "linux":
        obj = out + ".rt.o"
    else:
        obj = out + ".rt.obj"
    tgt = "x86_64-linux-gnu" if target == "linux" else "x86_64-windows-gnu"
    r = run([zig(), "cc", "-target", tgt, "-O1", "-g0", "-fno-sanitize=all", "-fno-stack-protector",
                        "-ffreestanding", "-fno-builtin", "-c", "-o", obj, rt], TOOL_TIMEOUT)
    if r.returncode:
        return None, r.stderr[-2000:]
    cmd = [c for c in cmd if c not in (rt, "-x", "c", "-ffreestanding", "-fno-builtin")]
    cmd.append(obj)
    r = run(cmd, TOOL_TIMEOUT)
    if gcc_opt(opt):
        os.remove(out + ".unit.o")
    for ext in ((".lib",) if types else (".lib", ".pdb")):
        try:
            os.remove(out + ext)
        except FileNotFoundError:
            pass
    if r.returncode:
        return None, r.stderr[-2000:]
    return path, None


def build_shared(unit, opt, out, types, rt, inc):
    """An ELF shared object at ELF_BASE (`sO1`): lld itself places it there,
    as `zig cc -shared` leaves a shared object at 0."""
    path = out + ".elf"
    objs = [out + ".unit.o", out + ".rt.o"]
    steps = [
        [zig(), "cc", "-target", "x86_64-linux-gnu", *cflags("linux", opt, types), *inc, "-c", "-o", objs[0], unit],
        [zig(), "cc", "-target", "x86_64-linux-gnu", "-O1", "-g0", "-fPIC", "-fno-sanitize=all",
         "-fno-stack-protector", "-ffreestanding", "-fno-builtin", "-c", "-o", objs[1], rt],
        [zig(), "ld.lld", "-shared", f"--image-base={ELF_BASE:#x}", "--no-gc-sections", "-z", "now", "-o", path,
         *objs],
    ]
    err = None
    for cmd in steps:
        r = run(cmd, TOOL_TIMEOUT)
        if r.returncode:
            err = r.stderr[-2000:]
            break
    for obj in objs:
        if os.path.exists(obj):
            os.remove(obj)
    return (None, err) if err else (path, None)


def elf_symbols(data):
    """Global and local FUNC/OBJECT symbols: name -> (address, size, kind)."""
    shoff, = struct.unpack_from("<Q", data, 0x28)
    shentsize, shnum = struct.unpack_from("<HH", data, 0x3A)
    sections = [struct.unpack_from("<IIQQQQIIQQ", data, shoff + i * shentsize) for i in range(shnum)]
    out = {}
    for s in sections:
        if s[1] != 2:  # SHT_SYMTAB
            continue
        strtab = sections[s[6]]
        for off in range(s[4], s[4] + s[5], 24):
            name_off, info, _other, shndx, value, size = struct.unpack_from("<IBBHQQ", data, off)
            kind = info & 0xF
            if kind not in (1, 2) or shndx == 0:
                continue
            start = strtab[4] + name_off
            name = data[start:data.index(b"\0", start)].decode()
            if name:
                out[name] = (value, size, "func" if kind == 2 else "object")
    return out


def pe_exports(data):
    pe, = struct.unpack_from("<I", data, 0x3C)
    opt = pe + 24
    base, = struct.unpack_from("<Q", data, opt + 24)
    nsec, = struct.unpack_from("<H", data, pe + 6)
    optsize, = struct.unpack_from("<H", data, pe + 20)
    secs = []
    for i in range(nsec):
        o = opt + optsize + 40 * i
        vsize, va, rsize, raw = struct.unpack_from("<IIII", data, o + 8)
        secs.append((va, max(vsize, rsize), raw))

    def off(rva):
        for va, size, raw in secs:
            if va <= rva < va + size:
                return raw + rva - va
        raise ValueError("rva outside sections")

    erva, esize = struct.unpack_from("<II", data, opt + 112)
    if not erva:
        return {}
    e = off(erva)
    nfun, nnames, afun, anames, aord = struct.unpack_from("<IIIII", data, e + 20)
    out = {}
    for i in range(nnames):
        nrva, = struct.unpack_from("<I", data, off(anames) + 4 * i)
        ordinal, = struct.unpack_from("<H", data, off(aord) + 2 * i)
        frva, = struct.unpack_from("<I", data, off(afun) + 4 * ordinal)
        no = off(nrva)
        name = data[no:data.index(b"\0", no)].decode()
        out[name] = (base + frva, 0, "func")
    return out


def symbols(path):
    data = open(path, "rb").read()
    return elf_symbols(data) if data[:4] == b"\x7fELF" else pe_exports(data)


# --------------------------------------------------------------- the text
class Finding(Exception):
    """A difference the translation itself establishes (a claim about where
    the result is), reported without running."""

    def __init__(self, category, detail):
        super().__init__(detail)
        self.category, self.detail = category, detail


class Limit(Exception):
    """The text uses something the harness cannot run."""


# A guessed return type (`--readable`) is marked after the type: `void /*~*/ f(`.
HEADER = re.compile(r"^((?:/\*[^*]*\*/\s*)*)((?:(?:const|struct|union|enum|unsigned|signed)\s+)*[A-Za-z_]\w*"
                    r"(?:\s*\*+\s*|\s+))(?:/\*~\*/\s*)?([A-Za-z_~][\w:~]*)\((.*?)\)\s*\{\s*(?://.*)?$")
EFFECT_ARG = re.compile(r"\s*(&?)(\w+)\s*=(?!=)\s*(.*)$", re.S)
# Comments zword puts before a call argument or a result that is a
# floating-point register's bits: `/*xmm1*/ v`, `/*double*/ v`, `/*float*/ v`.
FLOAT_MARK = re.compile(r"/\*(xmm\d+|double|float)\*/")
MARK = re.compile(r"^\s*T1FM_(\w+)\s+", re.S)
RT_PROTOS = {
    "memcpy": ("p", ["p", "p", "u64"]), "memmove": ("p", ["p", "p", "u64"]),
    "memset": ("p", ["p", "i32", "u64"]), "memcmp": ("i32", ["p", "p", "u64"]),
}


def rt_proto(name):
    ret, params = RT_PROTOS[name]
    conv = {"p": "void*", "u64": "uint64_t", "i32": "int32_t"}
    return Proto(name, CType(conv[ret]), [CType(conv[p]) for p in params], 0)


def ctype_of_param(decl):
    """`uint32_t rdi`, `const char *rdi`, `float xmm0` -> (type text, name). A
    `float` no call shows is marked as a guess, `float xmm0 /*~*/`."""
    decl = re.sub(r"\s*/\*~\*/$", "", decl.strip())
    m = re.match(r"^(.*?)([A-Za-z_]\w*)$", decl)
    if not m:
        raise Limit(f"parameter {decl!r}")
    return m.group(1).strip(), m.group(2)


def value_from_bits(ctype, bits):
    """C expression of type ctype from a uint128_t expression of its bits."""
    t = ctype.replace("const", "").strip()
    if t == "float":
        return f"t1_as_float({bits})"
    if t == "double":
        return f"t1_as_double({bits})"
    if t in ("uint128_t", "int128_t", "zw_u128"):
        return f"(({t})({bits}))"
    if t.startswith("__m128"):
        return f"(({t})(uint128_t)({bits}))"
    if t.endswith("*"):
        return f"(({ctype})(uintptr_t)(uint64_t)({bits}))"
    # A bool argument is the low byte of its register (System V and
    # Microsoft x64 leave the rest unspecified).
    if t in ("_Bool", "bool"):
        return f"(({ctype})(uint8_t)({bits}))"
    return f"(({ctype})({bits}))"


# The text's entry stack pointer: 8 below a 16-byte boundary, as at the entry
# of every function both ABIs call (the call pushed the return address), so
# a frame slot the code accesses as aligned is aligned in the text too.
STK_ENTRY = 0x3E10000000 + 0xBFF8


# The structures of a two-register result (include/zword.h), with their
# members' registers in order.
PAIR_TYPES = {"zw_rax_rdx": ("rax", "rdx"), "zw_xmm0_xmm1": ("xmm0", "xmm1"),
              "zw_rax_xmm0": ("rax", "xmm0")}


def wrapper(proto, target, header, index, renames, forwards=False):
    """The definition t1w_<index>: the function's real prototype, the entry
    registers set as the caller leaves them, the text called with each of
    its parameters taken from its place."""
    marks, rtype, plist = header
    abi = "__attribute__((ms_abi)) " if target == "windows" else ""
    params = ", ".join(f"{p.c()} a{i}" for i, p in enumerate(proto.params)) or "void"
    rdecl = "uint8_t" if proto.ret.kind == "b" else proto.ret.c()
    lines = [f"{rdecl} {abi}t1w_{index}({params}) {{", "    t1_enter_patterns();", "    t1_pair_known = 0;",
             f"    zr_entry.gpr[4] = {STK_ENTRY:#x}ULL;"]
    xmm = {}
    stack = {0: "0x7e7e7e7e7e7e7e7eULL"}
    for i, (p, place) in enumerate(zip(proto.params, places(proto, target))):
        if p.floating:
            upper = "T1_UPPER_XMM_F" if p.kind == "f" else "T1_UPPER_XMM_D"
            bits = f"(t1_from_{'float' if p.kind == 'f' else 'double'}(a{i}) | {upper})"
        elif p.kind == "p":
            bits = f"(uint128_t)(uint64_t)(uintptr_t)a{i}"
        else:
            # Narrow integers: the bytes the convention leaves unspecified
            # hold A5 (`narrow_word`).
            bits = f"(uint128_t){narrow_word(p, f'a{i}', target)}" if p.bits < 64 else f"(uint128_t)(uint64_t)a{i}"
        if place[0] == "gpr":
            lines.append(f"    zr_entry.gpr[{GPR.index(place[1])}] = (uint64_t)({bits});")
        elif place[0] == "xmm":
            xmm[place[1]] = bits
        else:
            stack[place[1]] = f"(uint64_t)({bits})"
    lines.append("    zr_shim_enter();")
    for n in range(16):
        lines.append(f"    xmm{n} = {xmm.get(n, f't1_xmm_pattern({n})')};")
    for off, v in sorted(stack.items()):
        lines.append(f"    *(uint64_t *)({STK_ENTRY:#x}ULL + {off:#x}) = {v};")
    args = []
    decls = [d for d in zt.split_args(plist) if d.strip() and d.strip() != "void"]
    # A header that lists the source's parameters, one for one, under the
    # prototype's names (a typed signature whose count differs from the
    # header it replaces, so no register pairs with each name): each is
    # where the convention passes it. Not with a result returned through
    # a hidden pointer, which `places` does not count.
    placed = places(proto, target) if len(decls) == len(proto.params) and proto.ret.kind != "s" else None
    for i, decl in enumerate(decls):
        ctype, pname = ctype_of_param(decl)
        pname = renames.get(pname, pname)
        m = re.match(r"stack_([0-9a-f]+)$", pname)
        if pname in GPR:
            bits = f"(uint128_t){pname}"
        elif re.match(r"xmm\d+$", pname):
            bits = pname
        elif m:
            bits = f"(uint128_t)*(uint64_t *)({STK_ENTRY:#x}ULL + 0x{m.group(1)})"
        elif placed is not None and placed[i][0] == "gpr":
            bits = f"(uint128_t){placed[i][1]}"
        elif placed is not None and placed[i][0] == "xmm":
            bits = f"xmm{placed[i][1]}"
        elif placed is not None:
            bits = f"(uint128_t)*(uint64_t *)({STK_ENTRY:#x}ULL + {placed[i][1]:#x})"
        else:
            raise Limit(f"parameter {pname} is not a register or stack slot")
        args.append(value_from_bits(ctype, bits))
    call = f"t1b_{index}({', '.join(args)})"
    rt = rtype.strip()
    float_mark = FLOAT_MARK.search(marks or "")
    text_class = "void" if rt == "void" else "xmm" if (float_mark or rt in ("float", "double")) else "rax"
    src = proto.ret
    # A two-register result (`zw_rax_rdx`, `zw_xmm0_xmm1`, `zw_rax_xmm0`):
    # the source's scalar is the member of the register its type is
    # returned in.
    pair = PAIR_TYPES.get(rt)
    if src.kind == "s":
        # A structure in two registers: the text's members, each the
        # eightbyte of its register.
        (r0, _), (r1, _), _ = PAIR_STRUCTS[src.base]
        if pair is None:
            if "/*?*/" in (marks or "") or "/*~*/" in (marks or ""):
                raise Limit(f"the text returns {rt}, unknown; the function returns {r0} and {r1}")
            raise Finding("return_pair_missing", f"the text returns {rt}; the function returns {r0} and {r1}")
        if set(pair) != {r0, r1}:
            raise Finding("return_pair_kind", f"the text returns {rt}; the function returns {r0} and {r1}")
        lines.append(f"    {rt} d = {call};")
        lines.append(f"    uint64_t w[2] = {{(uint64_t)d.{r0}, (uint64_t)d.{r1}}};")
        lines.append(f"    {src.base} v;")
        lines.append("    __builtin_memcpy(&v, w, sizeof v);")
        lines.append("    return v;")
        lines.append("}")
        return "\n".join(lines) + "\n"
    if pair is not None and src.kind != "v":
        # A function that returns one scalar.
        raise Finding("return_pair", f"the text returns {rt}; the function returns one register")
    if pair is not None:
        member = "xmm0" if src.floating and "xmm0" in pair else pair[0]
        if src.kind != "v":
            call = f"({call}).{member}"
        rt = "uint128_t" if member.startswith("xmm") else "uint64_t"
        text_class = "xmm" if member.startswith("xmm") else "rax"
    if src.kind == "v":
        lines.append(f"    {call};")
    elif text_class == "void":
        raise Finding("return_void", "the text returns nothing; the function returns a value")
    elif src.floating and forwards:
        # Every return hands on a callee's result (`return f(x);`): the
        # function returns whatever registers the callee left, whichever
        # the text's header names.
        conv = "t1_as_float" if src.kind == "f" else "t1_as_double"
        lines.append(f"    {call};")
        lines.append(f"    return {conv}(t1_last_xmm0);")
    elif src.floating and text_class == "rax":
        raise Finding("return_register", "the text returns its result in rax; the function returns it in xmm0")
    elif not src.floating and text_class == "xmm":
        raise Finding("return_register", "the text returns its result in xmm0; the function returns it in rax")
    elif src.floating:
        conv = "t1_as_float" if src.kind == "f" else "t1_as_double"
        if rt in ("float", "double"):
            lines.append(f"    return {conv}(t1_from_{rt}({call}));")
        else:
            lines.append(f"    return {conv}((uint128_t){call});")
    elif src.kind == "p":
        lines.append(f"    return (void *)(uintptr_t)(uint64_t){call};")
    elif src.kind == "b":
        # A bool is the low byte of rax.
        lines.append(f"    return (uint8_t)(uint64_t){call};")
    else:
        lines.append(f"    return ({src.c()})(uint64_t){call};")
    lines.append("}")
    return "\n".join(lines) + "\n"


def callee_shim(proto, address, target, cname, typed=False):
    """t1c_<cname>: calls an image function through its real prototype with
    each argument given as register bits, in source order; records its
    result registers for `__result_<reg>()`. In a typed unit zword knows
    the prototype, and the text's argument is the C value the call
    converts to the parameter's type (`!= 0` for a bool); elsewhere it is
    the register, whose low byte a bool parameter reads."""
    abi = "__attribute__((ms_abi)) " if target == "windows" else ""
    formals = ", ".join(f"uint128_t b{i}" for i in range(len(proto.params))) or "void"
    actual = []
    for i, p in enumerate(proto.params):
        if p.kind == "f":
            actual.append(f"t1_as_float(b{i})")
        elif p.kind == "d":
            actual.append(f"t1_as_double(b{i})")
        elif p.kind == "p":
            actual.append(f"(void *)(uintptr_t)(uint64_t)b{i}")
        elif p.kind == "b":
            actual.append(f"(_Bool)b{i}" if typed else f"(_Bool)(uint8_t)b{i}")
        else:
            actual.append(f"({p.c()})b{i}")
    ptypes = ", ".join(p.c() for p in proto.params) or "void"
    fn = f"(({proto.ret.c()} ({abi}*)({ptypes})){address:#x}ULL)"
    call = f"{fn}({', '.join(actual)})"
    # RDX and XMM1 are known only after a callee returning a pair: a call
    # through a pointer may have set `t1_pair_known` before this one.
    body = ["t1_pair_known = 0;", "t1_last_rax = 0x5a5a5a5a5a5a5a5aULL;", "t1_last_xmm0 = t1_xmm_pattern(0);"]
    if proto.ret.kind == "v":
        body.append(f"{call};")
    elif proto.ret.kind == "s":
        # Each eightbyte in the register it is returned in.
        (r0, _), (r1, _), _ = PAIR_STRUCTS[proto.ret.base]
        # RDX and XMM1 are read only after such a callee (`t1_pair_known`,
        # cleared as the text is entered and at every callee).
        body.append(f"{{ {proto.ret.base} v = {call}; uint64_t w[2] = {{0, 0}}; __builtin_memcpy(w, &v, sizeof v); "
                    f"t1_last_{r0} = w[0]; t1_last_{r1} = w[1]; t1_pair_known = 1; }}")
    elif proto.ret.floating:
        kind = "float" if proto.ret.kind == "f" else "double"
        body.append(f"t1_last_xmm0 = t1_from_{kind}({call});")
    elif proto.ret.kind == "p":
        body.append(f"t1_last_rax = (uint64_t)(uintptr_t){call};")
    else:
        body.append(f"t1_last_rax = (uint64_t){call};")
    body.append("return t1_last_rax;")
    return f"static uint64_t t1c_{cname}({formals}) {{\n    " + "\n    ".join(body) + "\n}\n"


def prototype_results(body, protos):
    """In a typed unit, a call inside an expression has the type its
    prototype says, as it does for a reader with the debug information:
    `(int64_t)k_d(d, 1)` converts the `double` of XMM0. A call that is the
    whole of what a statement assigns, returns or runs stays the register
    the text's own declaration says it is, so that a text that takes RAX for
    a `double` still differs. Returns the body and the names so called."""
    out, at, named = [], 0, set()
    masked = zt.mask_strings(body)
    for m in re.finditer(r"\bt1c_(\w+)\(", masked):
        proto = protos.get(m.group(1))
        if proto is None or not (proto.ret.floating or proto.ret.kind == "i"):
            continue
        before, after = masked[:m.start()].rstrip(), masked[zt.matching(masked, m.end() - 1) + 1:].lstrip()
        assigned = before.endswith("=") and before[-2:-1] not in ("=", "!", "<", ">")
        whole = after.startswith(";") and (assigned or before.endswith((";", "{", "}"))
                                           or re.search(r"\breturn$", before))
        if whole:
            continue
        out.append(body[at:m.start()] + f"t1p_{m.group(1)}(")
        at = m.end()
        named.add(m.group(1))
    return "".join(out) + body[at:], named


def prototype_shim(proto, cname):
    """t1p_<cname>: t1c_<cname> with the result its prototype states."""
    formals = ", ".join(f"uint128_t b{i}" for i in range(len(proto.params))) or "void"
    call = f"t1c_{cname}({', '.join(f'b{i}' for i in range(len(proto.params)))})"
    value = f"({proto.ret.c()}){call}"
    if proto.ret.floating:
        value = f"({call}, t1_as_{'float' if proto.ret.kind == 'f' else 'double'}(t1_last_xmm0))"
    return f"static {proto.ret.c()} t1p_{cname}({formals}) {{ return {value}; }}\n"


def unused_unknown(proto, target, args, notes):
    """`args` with each `?` the callee takes no parameter for replaced by 0:
    the text claims nothing for it, and the callee never reads it. A `?` at
    a position the callee takes stays. Microsoft x64 places arguments by
    position; System V lists the integer arguments before the marked
    floating-point ones."""
    if not any(a.strip() == "?" for a in args) or any(a.strip() == "..." for a in args):
        return args
    if target == "windows":
        taken = len(proto.params)
        positions = range(len(args))
    else:
        taken = sum(1 for p in proto.params if not p.floating)
        ints = [i for i, a in enumerate(args) if not MARK.match(a)]
        positions = [ints.index(i) if i in ints else -1 for i in range(len(args))]
    out = list(args)
    for i, a in enumerate(args):
        if a.strip() == "?" and positions[i] >= taken:
            out[i] = "0"
            notes.add("call_unused_unknown_args")
    return out


def call_arguments(proto, target, args, notes, typed=False):
    """The shim's arguments in source order from zword's argument list.
    Microsoft x64: by position. System V: zword lists the integer arguments,
    then the floating-point ones (each marked /*xmmN*/, /*double*/ or
    /*float*/). An argument the text does not give is what its register
    holds: the entry value (the text claims nothing else for it). In a typed
    unit a call that reads as the declared prototype has its arguments in
    source order, without marks."""
    given = []
    for a in args:
        m = MARK.match(a)
        given.append((m.group(1) if m else None, MARK.sub("", a) if m else a))
    slots = places(proto, target)
    out = [None] * len(proto.params)

    def entry(place):
        if place[0] == "gpr":
            return f"(uint128_t){place[1]}"
        if place[0] == "xmm":
            return f"xmm{place[1]}"
        return "(uint128_t)0"

    if target == "windows":
        for i in range(len(proto.params)):
            out[i] = f"T1_BITS({given[i][1]})" if i < len(given) else entry(slots[i])
        if len(given) > len(proto.params):
            notes.add("call_extra_args")
        if len(given) < len(proto.params):
            notes.add("call_args_from_registers")
    elif typed and len(given) == len(proto.params) and not any(m for m, _ in given):
        out = [f"T1_BITS({a})" for _, a in given]
    else:
        ints = [a for m, a in given if not m]
        floats = [a for m, a in given if m]
        ip = [i for i, p in enumerate(proto.params) if not p.floating]
        fp = [i for i, p in enumerate(proto.params) if p.floating]
        for lst, params in ((ints, ip), (floats, fp)):
            for k, i in enumerate(params):
                out[i] = f"T1_BITS({lst[k]})" if k < len(lst) else entry(slots[i])
            if len(lst) > len(params):
                notes.add("call_extra_args")
            if len(lst) < len(params):
                notes.add("call_args_from_registers")
    return out


def sysv_float_icalls(body):
    """`zr_icall`s with arguments marked floating-point (`T1FM_double v`)
    become `t1_sysv_ficall`, which passes those in XMM registers: each
    word is the register's bits (`T1FM_float 360.0f`), not the value
    converted to an integer."""
    out, at = [], 0
    for m in re.finditer(r"\bzr_icall\(", body):
        if m.start() < at:
            continue
        close = zt.matching(body, m.end() - 1)
        parts = zt.split_args(body[m.end():close])
        if len(parts) != 3:
            continue
        array = parts[2].strip()
        brace = array.find("{")
        if not array.startswith("(zr_u64[])") or brace < 0:
            continue
        words = [w.strip() for w in zt.split_args(array[brace + 1:zt.matching(array, brace)])][1:]
        floats = [w for w in words if re.match(r"T1FM_\w+\s", w)]
        if not floats:
            continue
        ints = [w for w in words if w not in floats]
        out.append(body[at:m.start()])
        out.append(f"t1_sysv_ficall({parts[0].strip()}, {len(ints)}, "
                   f"(zr_u64[]){{0{''.join(', ' + w for w in ints)}}}, {len(floats)}, "
                   f"(zr_u64[]){{0{''.join(', (zr_u64)T1_BITS(' + MARK.sub('', w) + ')' for w in floats)}}})")
        at = close + 1
    out.append(body[at:])
    return "".join(out)


def ms_float_icalls(body):
    """Microsoft x64: the words of `zr_icall`s marked floating-point
    (`T1FM_float 360.0f`) are the register's bits, not the value converted
    to an integer."""
    out, at = [], 0
    for m in re.finditer(r"\bzr_icall\(", body):
        if m.start() < at:
            continue
        close = zt.matching(body, m.end() - 1)
        parts = zt.split_args(body[m.end():close])
        if len(parts) != 3:
            continue
        array = parts[2].strip()
        brace = array.find("{")
        if not array.startswith("(zr_u64[])") or brace < 0:
            continue
        words = [w.strip() for w in zt.split_args(array[brace + 1:zt.matching(array, brace)])]
        if not any(MARK.match(w) for w in words):
            continue
        words = [f"(zr_u64)T1_BITS({MARK.sub('', w)})" if MARK.match(w) else w for w in words]
        out.append(body[at:m.start()])
        out.append(f"zr_icall({parts[0].strip()}, {parts[1].strip()}, (zr_u64[]){{{', '.join(words)}}})")
        at = close + 1
    out.append(body[at:])
    return "".join(out)


def float_results(body):
    """`float v = f(...)` and `v = f(...)` for a `v` declared `float` or
    `double`, where the value is one call: C reads such a callee's result as
    the low lane of XMM0, which the shims record (`t1_last_xmm0`), not as
    the integer they return."""
    kinds = {}
    for m in re.finditer(r"^[ \t]*(float|double)\s+([^;=()]+?)\s*(?:=[^=][^;]*)?;", body, re.M):
        for name in m.group(2).split(","):
            kinds[name.strip()] = m.group(1)

    def one(m):
        kind = kinds.get(m.group(2))
        value = m.group(3).strip()
        call = value
        while call.startswith("(") and zt.matching(call, 0) == len(call) - 1:
            call = call[1:-1].strip()
        if (kind is None or not re.match(r"(t1c_\w+|zr_icall|t1_sysv_ficall)\(", call)
                or zt.matching(call, call.index("(")) != len(call) - 1):
            return m.group(0)
        return f"{m.group(1)}{m.group(2)} = ({value}, t1_as_{kind}(t1_last_xmm0));"

    return re.sub(r"^([ \t]*(?:(?:float|double)[ \t]+)?)(\w+)[ \t]*=(?!=)([^;]*);", one, body, flags=re.M)


def translate(text, proto, target, index, protos, syms, renames=None, types=None):
    """zword's text of one function as a C unit defining t1w_<index>; also
    the notes on harness rules it needed. `types` are the declarations of a
    typed unit, which the text is read with."""
    renames = renames or {}
    notes = set()
    if EXTENDED_ARGUMENTS in text:
        notes.add("assumes_extended_arguments")
    if target == "windows":
        # Windows is LLP64: a C `long` zword prints (a prototype's, an
        # `_Interlocked` intrinsic's cast) is 32 bits there; the harness
        # compiles for x86-64 Linux, where it is 64 (the replay's rule).
        llp64 = zt.zword_llp64_longs(text)
        if zt.strip_comments(llp64) != zt.strip_comments(text):
            notes.add("llp64_longs")
        text = llp64
    lines = text.splitlines()
    head_i = next((i for i, l in enumerate(lines) if HEADER.match(l)), None)
    if head_i is None:
        raise Limit("no function header")
    m = HEADER.match(lines[head_i])
    marks, rtype, plist = m.group(1), m.group(2).strip(), m.group(4)
    # A guessed return type (`uint64_t /*~*/ f(`, the readable view) claims
    # no more than an unknown one.
    if "/*~*/" in lines[head_i].split("(")[0]:
        marks = (marks or "") + "/*~*/"
    # `auto`: the function returns whatever its callees return, in rax or
    # xmm0. The harness compiles it with the register the source's type is
    # returned in, so the test still checks the body: a callee's result is
    # that register as the callee left it.
    auto_float = rtype == "auto" and proto.ret.floating
    if rtype == "auto":
        notes.add("auto_return")
        rtype = "uint128_t" if auto_float else "uint64_t"
        if auto_float:
            marks = (marks or "") + "/*xmm0*/"
    # Structure definitions the text prints before the header.
    before = zt.strip_comments("\n".join(lines[:head_i])).strip()
    body = "\n".join(lines[head_i + 1:])
    body = body.replace("/*?*/", " ")
    body = FLOAT_MARK.sub(lambda mo: f" T1FM_{mo.group(1)} ", body)
    body = zt.strip_comments(body)
    body = re.sub(r"\breturn\s+T1FM_(?:float|double)\s+([^\n]*?);[ \t]*$", r"return T1_LANE(\1);", body, flags=re.M)
    prelude = []

    def array_global(mo):
        prelude.append(f"#define g_{mo.group(2)} (({mo.group(1).strip()}*)0x{mo.group(2)}ULL)")
        return ""

    def named_global(mo):
        ty = mo.group(1).strip()
        for g in re.findall(r"g_([0-9a-f]+)", mo.group(2)):
            prelude.append(f"#define g_{g} (*({ty}*)0x{g}ULL)")
        return ""

    decl = r"((?:const |unsigned |signed |struct |union |enum )*[A-Za-z_]\w*(?: \*+|\s))\s*"
    body = re.sub(r"^[ \t]*extern " + decl + r"g_([0-9a-f]+)\[\];[ \t]*$", array_global, body, flags=re.M)
    body = re.sub(r"^[ \t]*extern " + decl + r"(g_[0-9a-f]+(?:, g_[0-9a-f]+)*);[ \t]*$", named_global, body,
                  flags=re.M)
    if re.search(r"^\s*extern\b", body, re.M):
        raise Limit("an extern declaration the harness does not know")
    # `return;` in a function with a result: that path claims nothing.
    if rtype != "void":
        body = zt.sub_code(r"\breturn\s*;", f"return (t1_unclaimed = 1, ({rtype})0);", body)
    by_addr = {a: n for n, (a, _s, k) in syms.items() if k == "func"}
    called = {}

    def call(name, args):
        if name in zt.C_KEYWORDS or name in zt.TYPE_WORDS:
            return None
        if zt.zword_is_effect(name):
            return effect(name, args)
        if name.startswith("__result_"):
            reg = name[len("__result_"):]
            # The callee shim records rax and xmm0, and rdx and xmm1 of a
            # two-register result (t1dec.h stops on them otherwise).
            if reg not in ("rax", "xmm0", "rdx", "xmm1"):
                return f"(zr_stop(\"result of {reg}\"), (uint128_t)0)"
            return None
        if zt.zword_is_intrinsic(name) or name.startswith("__"):
            return None
        target_name = name
        msub = re.match(r"sub_([0-9a-f]+)$", name)
        if msub:
            target_name = by_addr.get(int(msub.group(1), 16))
            if target_name is None:
                raise Limit(f"call to {name}, which is no known function")
        if target_name in protos or target_name in RT_PROTOS:
            if target_name not in syms:
                raise Limit(f"call to {target_name}, which the image does not name")
            called[target_name] = True
            p = protos.get(target_name) or rt_proto(target_name)
            args = unused_unknown(p, target, args, notes)
            kept = [a for a in args if a.strip() not in ("?", "...")]
            if len(kept) != len(args):
                # The text does not say what these arguments are.
                notes.add("call_unknown_args")
                return f"(zr_stop(\"call of {target_name} with unknown arguments\"), (uint64_t)0)"
            if target == "linux" and any(pl[0] == "stack" and q.floating
                                         for pl, q in zip(places(p, target), p.params)):
                # System V: the integer arguments, stack ones included, are
                # listed in order, and so are the marked floating-point ones;
                # the list has no rule for a floating-point argument that
                # travels on the stack.
                notes.add("call_stack_args")
                return f"(zr_stop(\"call of {target_name} with floating-point stack arguments\"), (uint64_t)0)"
            # `reg=value`: a register set for the call that the convention
            # does not pass; not an argument.
            regs = [a for a in kept if re.match(r"\s*(\w+)\s*=(?!=)", a) and
                    re.match(r"\s*(\w+)", a).group(1) in GPR + [f"xmm{i}" for i in range(16)]]
            kept = [a for a in kept if a not in regs]
            return f"t1c_{target_name}({', '.join(call_arguments(p, target, kept, notes, types is not None))})"
        if target_name in syms:
            raise Limit(f"call to {target_name}, whose prototype the harness does not know")
        return None

    def effect(name, args):
        reads, outs = [], []
        keyed = [EFFECT_ARG.match(a) for a in args]
        if args and not any(keyed):
            return f"(zr_stop(\"intrinsic {name[2:]}\"), (zw_u128)0)"
        for a, k in zip(args, keyed):
            if not k:
                raise Limit(f"effect argument without a register: {a.strip()[:40]}")
            (outs if k.group(1) else reads).append((k.group(2), k.group(3).strip()))
        fields = ", ".join(f".{r} = ({'zw_u128' if re.match(r'((xmm|v)[0-9]+|src)$', r) else 'zr_u64'})({v})"
                           for r, v in reads)
        mask = " | ".join(f"ZW_HAS({r})" for r, _ in reads) or "0"
        state = f"zw_effect(\"{name[2:]}\", (zw_state){{{fields}{', ' if fields else ''}.set = {mask}}})"
        if outs:
            assigns = "".join(f" T1_RESULT({v}, zw_o_.{r});" for r, v in outs)
            return f"({{ zw_state zw_o_ = {state};{assigns} zw_o_; }})"
        return state

    body = zt.rewrite_calls(body, call)
    if target == "linux":
        # System V passes the arguments the text marks floating-point in
        # XMM registers, in order after the integer ones.
        body = sysv_float_icalls(zt.rewrite_indirect(body))
    else:
        body = ms_float_icalls(zt.rewrite_indirect(body))
    body = re.sub(r"\bT1FM_\w+\s+", "", body)
    body = float_results(zt.rewrite_indirect(body))
    # Image names used as values: functions and data are their addresses.
    defined = set(re.findall(r"#define (\w+)", "\n".join(prelude)))
    for ident in sorted(zt.identifiers(body)):
        if ident in defined:
            continue
        msub = re.match(r"sub_([0-9a-f]+)$", ident)
        if msub:
            prelude.append(f"#define {ident} ((uint64_t)0x{msub.group(1)}ULL)")
        elif ident in syms and ident not in called:
            addr, _size, kind = syms[ident]
            if kind == "func":
                prelude.append(f"#define {ident} ((uint64_t){addr:#x}ULL)")
            else:
                prelude.append(f"#define {ident} (*(unsigned char (*)[1])({addr:#x}ULL))")
        elif zt.zword_is_intrinsic(ident):
            fam = next((f for f in zt.ZW_FAMILIES if f[0].match(ident)), None)
            if fam:
                prelude.append(f"#define {ident}{fam[1](fam[0].match(ident))}")
            elif ident in zt.ZW_STOPS:
                prelude.append(f"#define {ident}(...) zr_stop(\"{ident[2:]}\")")
        elif re.match(r"g_[0-9a-f]+$", ident):
            prelude.append(f"#define {ident} (*(unsigned char (*)[1])0x{ident[2:]}ULL)")
        elif re.match(r"(unknown|undefined)_\w+$", ident):
            prelude.append(f"#define {ident} (zw_unknown(\"{ident}\"))")
    if auto_float:
        def lane(span):
            value = span.group(1).strip()
            if re.match(r"t1c_\w+\(", value) and zt.matching(value, value.index("(")) == len(value) - 1:
                return f"return ({value}, (uint128_t)t1_last_xmm0);"
            # A call through a pointer keeps what the callee left in XMM0
            # too (`t1_ms_icall` and `t1_sysv_icall` in runner.c).
            call = value
            while call.startswith("(") and zt.matching(call, 0) == len(call) - 1:
                call = call[1:-1].strip()
            if (re.match(r"(zr_icall|t1_sysv_ficall)\(", call)
                    and zt.matching(call, call.index("(")) == len(call) - 1):
                return f"return ({call}, (uint128_t)t1_last_xmm0);"
            return f"return T1_LANE({value});"
        body = zt.sub_code(r"\breturn\b([^;]*[^;\s][^;]*);", lane, body)
    typed_calls = set()
    if types is not None:
        body, typed_calls = prototype_results(body, protos)
    returns = re.findall(r"\breturn\b([^;]*);", zt.mask_strings(body))
    forwards = bool(returns) and all(re.match(r"\s*(t1c_\w+|\(zr_stop)\(", r) and
                                     zt.matching(r.strip(), r.strip().index("(")) == len(r.strip()) - 1
                                     for r in returns)
    if forwards:
        notes.add("forwarded_result")
    shims = []
    for target_name in sorted(called):
        p = protos.get(target_name) or rt_proto(target_name)
        shims.append(callee_shim(p, syms[target_name][0], target, target_name, types is not None))
        if target_name in typed_calls:
            shims.append(prototype_shim(p, target_name))
    head = f"static {rtype} t1b_{index}({plist}) {{"
    pairs = [PAIR_STRUCTS[n][2] for n in sorted(PAIR_STRUCTS)]
    src = ["#include \"zr_runtime.h\"", "#include \"zword.h\"", "#include \"t1dec.h\"", types or "", *pairs, before,
           *prelude, *shims,
           head, body, wrapper(proto, target, (marks, rtype, plist), index, renames, forwards)]
    return "\n".join(src) + "\n", sorted(notes)


# --------------------------------------------------------------- zword
def zword_text(zword_bin, store, image, name):
    """zword's text of a function: {text, status, renames} or an error."""
    # A budget no run reaches: the answer never depends on the machine's speed.
    # T1_READABLE=1 (`fast --readable`): the `--readable` view, guesses and all.
    readable = ["--readable"] if os.environ.get("T1_READABLE") else []
    r = run([zword_bin, "decompile", "--store", store, image, name, "--no-pdb", "--budget-ms", "3600000"]
            + readable, TOOL_TIMEOUT)
    try:
        j = json.loads(r.stdout)
    except ValueError:
        return None, (r.stdout + r.stderr)[-500:]
    text = j.get("pseudocode")
    if text:
        # A PDB prototype's spelling of the convention and of 64-bit
        # integers, as the corpus declares them.
        text = text.replace(" __cdecl ", " ").replace("unsigned long long", "uint64_t").replace("long long", "int64_t")
    if not text:
        return None, json.dumps({k: j.get(k) for k in ("status", "message")})[:500]
    renames = {}
    for n in (j.get("names") or {}).get("inferred", []):
        if n.get("source") == "argument" and n.get("was"):
            renames[n["name"]] = n["was"]
    # A typed unit's parameters, named by its signature: the header the
    # signature replaces names the registers in the same order.
    for n in (j.get("types") or {}).get("substitutions", []):
        # A register or stack slot replaced by the parameter's name (not an
        # expression around one: `*(double*)&stack_30`, `_mm_cvtss_f32(xmm0)`).
        if n.get("kind") == "parameter" and re.fullmatch(r"\w+", n.get("was") or ""):
            renames[n["shown"]] = n["was"]
        if n.get("kind") == "signature" and n.get("was"):
            shown, was = (re.split(r",\s*", side[side.index("(") + 1:side.rindex(")")])
                          for side in (n["shown"], n["was"]))
            if len(shown) == len(was):
                # Floating-point parameters are the XMM registers in order,
                # the others the general registers in order (System V lists
                # the integer registers first whatever the prototype's
                # order), and those left the stack slots in order.
                def floating(decl):
                    return re.match(r"\s*(const\s+)?(float|double)\s+\w+\s*$", decl) is not None

                def xmm(decl):
                    return re.search(r"\bxmm\d+\s*$", decl) is not None

                def stack(decl):
                    return re.search(r"\bstack_[0-9a-f]+\s*$", decl) is not None

                pairs = (list(zip([a for a in shown if floating(a)], [b for b in was if xmm(b)]))
                         + list(zip([a for a in shown if not floating(a)],
                                    [b for b in was if not xmm(b) and not stack(b)])))
                paired = {a for a, _ in pairs}
                pairs += list(zip([a for a in shown if a not in paired], [b for b in was if stack(b)]))
                for a, b in pairs:
                    ma, mb = re.search(r"(\w+)\s*$", a), re.search(r"(\w+)\s*$", b)
                    if ma and mb and ma.group(1) != mb.group(1):
                        renames[ma.group(1)] = mb.group(1)
    return {"text": text, "status": j.get("status"), "renames": renames}, None


def emulate(zword_bin, store, image, proto, target, vector):
    """zword's emulator on one input: (return word, {address: byte}) or an
    error string."""
    cmd = [zword_bin, "emulate", "--store", store, image, proto.name, "--no-pdb", "--unknown-calls", "stop",
           "--max-instructions", "2000000", "--limit", "64"]
    for i, (p, place) in enumerate(zip(proto.params, places(proto, target))):
        w = vector[i]
        if p.floating:
            # The whole register, as the native call gives it.
            w = (w & 0xFFFFFFFF) | 0xC3C3C3C300000000 if p.kind == "f" else w
            if place[0] == "xmm":
                w |= 0xC3C3C3C3C3C3C3C3 << 64
        elif p.kind in ("i", "b") and p.bits < 64:
            w = narrow_word_value(p, w, target)
        if place[0] == "stack":
            return None, "stack argument"
        reg = place[1] if place[0] == "gpr" else f"xmm{place[1]}"
        cmd += ["--reg", f"{reg}={w:#x}"]
    kind, seed = vector[-2], vector[-1]
    for s in range(BUF_COUNT):
        cmd += ["--patch", f"{buf_addr(s, 0):#x}={fill(kind, seed, s, BUF_SIZE).hex()}"]
    r = run(cmd, TOOL_TIMEOUT)
    try:
        j = json.loads(r.stdout)
    except ValueError:
        return None, (r.stdout + r.stderr)[-300:]
    stop = j.get("stop") or {}
    if stop.get("reason") != "returned":
        why = stop or {"status": j.get("status"), "message": j.get("message")}
        return None, f"stopped: {json.dumps(why)[:200]}"
    ret = j.get("return", {})
    mem = {}
    pages = j.get("memory_written", {})
    for rng in pages.get("ranges", []):
        start = int(rng.get("address", rng.get("start", "0")), 16)
        data = bytes.fromhex(rng.get("bytes", rng.get("hex", "")))
        for k, b in enumerate(data):
            mem[start + k] = b
    if pages.get("next_offset") is not None:
        return None, "memory listing truncated"
    return (ret, mem), None


# --------------------------------------------------------------- one image
def cc_runner():
    return [zig(), "cc", "-target", "x86_64-linux-gnu"]


def compile_unit(c_path, o_path):
    # Pattern-initialised locals: a text that reads a variable it never set
    # reads the same bytes on every run.
    cmd = [*cc_runner(), "-O0", "-fwrapv", "-fno-strict-aliasing", "-fno-sanitize=all", "-w", "-c",
           "-ftrivial-auto-var-init=pattern",
           "-Wno-error=int-conversion", "-Wno-error=incompatible-pointer-types",
           "-I", HERE, "-I", os.path.join(REPO, "include"), "-I", os.path.join(REPLAY, "harness"),
           "-o", o_path, c_path]
    r = run(cmd, TOOL_TIMEOUT)
    if r.returncode:
        err = [l for l in r.stderr.splitlines() if "error:" in l]
        return (err[0] if err else r.stderr.strip()[:300]).split("error:", 1)[-1].strip()
    return None


# The other lanes of a float or double argument register, and the other
# bytes of a narrow integer's: what the text is given there (t1dec.h).
UPPER_XMM_F = "(((unsigned __int128)0xc3c3c3c3c3c3c3c3ULL << 64) | 0xc3c3c3c300000000ULL)"
UPPER_XMM_D = "((unsigned __int128)0xc3c3c3c3c3c3c3c3ULL << 64)"


def narrow_word(p, value, target):
    """The C expression of the 64-bit register word a narrow integer
    argument `value` arrives in: System V callers extend it to 32 bits (as
    the compilers assume) and leave the upper half unspecified; Microsoft
    x64 callers leave every byte above the value's unspecified. The
    unspecified bytes hold A5 (above the type on System V too in the
    unextended pass)."""
    if target == "windows" or RAW_SYSV:
        mask = (1 << p.bits) - 1
        return (f"((uint64_t)(uint{p.bits}_t)({value}) | "
                f"{0xA5A5A5A5A5A5A5A5 & ~mask & 0xFFFFFFFFFFFFFFFF:#x}ULL)")
    ext = f"(uint32_t)(int32_t)({value})" if p.signed else f"(uint32_t)({value})"
    return f"((uint64_t){ext} | 0xa5a5a5a500000000ULL)"


def narrow_word_value(p, w, target):
    """`narrow_word` of the input word `w`, as a number (the emulator's)."""
    mask = (1 << p.bits) - 1
    if target == "windows" or RAW_SYSV:
        return (w & mask) | (0xA5A5A5A5A5A5A5A5 & ~mask & 0xFFFFFFFFFFFFFFFF)
    v = w & mask
    if p.signed and v >> (p.bits - 1):
        v |= ~mask
    return (v & 0xFFFFFFFF) | 0xA5A5A5A500000000


def lane_invoker(proto, target, index):
    """The native call of a function with a float or double parameter in an
    XMM register, through t1_sysv_call_lanes or t1_ms_call_lanes: every
    argument register whole, as the text's wrapper gives it, so the machine
    code reads the same lanes the text does (a call through the C prototype
    would pass the scalar with zero lanes above it)."""
    lines = [f"static void t1i_{index}(void *fn, const uint64_t *a, uint64_t *r) {{",
             "    zr_u64 g[6] = {0}, s[16] = {0};",
             "    unsigned __int128 x[8];",
             "    for (int n = 0; n < 8; n++) x[n] = ((unsigned __int128)0xd2d2d2d2d2d2d2d2ULL << 64) | 0xd2d2d2d2d2d2d2d2ULL;"]
    gprs = SYSV_INT if target == "linux" else MS_INT
    base = 8 if target == "linux" else 0x28
    for i, (p, place) in enumerate(zip(proto.params, places(proto, target))):
        if p.kind == "f":
            bits = f"({UPPER_XMM_F} | (uint32_t)a[{i}])"
        elif p.kind == "d":
            bits = f"({UPPER_XMM_D} | (uint64_t)a[{i}])"
        elif p.kind == "p" or p.bits >= 64:
            bits = f"(unsigned __int128)a[{i}]"
        else:
            bits = f"(unsigned __int128){narrow_word(p, f'({p.c()})a[{i}]', target)}"
        if place[0] == "gpr":
            lines.append(f"    g[{gprs.index(place[1])}] = (zr_u64){bits};")
        elif place[0] == "xmm":
            lines.append(f"    x[{place[1]}] = {bits};")
        else:
            k = (place[1] - base) // 8
            if k >= 16:
                return None
            lines.append(f"    s[{k}] = (zr_u64){bits};")
    call = "t1_sysv_call_lanes" if target == "linux" else "t1_ms_call_lanes"
    lines.append(f"    {call}((zr_u64)fn, g, x, s);")
    ret = proto.ret
    if ret.kind == "v":
        lines.append("    r[0] = 0;")
    elif ret.kind == "f":
        lines.append("    r[0] = (uint32_t)t1_last_xmm0;")
    elif ret.kind == "d":
        lines.append("    r[0] = (uint64_t)t1_last_xmm0;")
    elif ret.kind == "p" or ret.bits >= 64:
        lines.append("    r[0] = t1_last_rax;")
    elif ret.kind == "b":
        lines.append("    r[0] = (uint8_t)t1_last_rax;")
    else:
        lines.append(f"    r[0] = t1_last_rax & {(1 << ret.bits) - 1:#x}ULL;")
    lines.append("}")
    return "\n".join(lines) + "\n"


def invoker(proto, target, index):
    # Whole registers wherever the convention leaves bytes of an argument
    # register unspecified: a float or double in an XMM register, a narrow
    # integer.
    if proto.ret.kind != "s" and any((p.floating and place[0] == "xmm") or (p.kind in ("i", "b") and p.bits < 64)
                                     for p, place in zip(proto.params, places(proto, target))):
        lanes = lane_invoker(proto, target, index)
        if lanes:
            return lanes
    abi = "__attribute__((ms_abi)) " if target == "windows" else ""
    ptypes = ", ".join(p.c() for p in proto.params) or "void"
    args = []
    for i, p in enumerate(proto.params):
        if p.kind == "f":
            args.append(f"t1_f(a[{i}])")
        elif p.kind == "d":
            args.append(f"t1_d(a[{i}])")
        elif p.kind == "p":
            args.append(f"(void *)a[{i}]")
        else:
            args.append(f"({p.c()})a[{i}]")
    call = f"(({proto.ret.c()} ({abi}*)({ptypes}))fn)({', '.join(args)})"
    if proto.ret.kind == "v":
        body = f"{call}; r[0] = 0;"
    elif proto.ret.kind == "s":
        body = pair_words(proto.ret, call)
    elif proto.ret.kind == "f":
        body = f"r[0] = t1_bf({call});"
    elif proto.ret.kind == "d":
        body = f"r[0] = t1_bd({call});"
    elif proto.ret.kind == "p":
        body = f"r[0] = (uint64_t){call};"
    elif proto.ret.signed or proto.ret.kind == "b":
        m = (1 << proto.ret.bits) - 1
        body = f"r[0] = (uint64_t){call} & {m:#x}ULL;"
    else:
        body = f"r[0] = (uint64_t){call};"
    return f"static void t1i_{index}(void *fn, const uint64_t *a, uint64_t *r) {{ {body} }}\n"


def ret_code(t):
    return {"v": "v", "f": "f", "d": "d", "s": "s"}.get(t.kind, "i")


def pair_words(ctype, value):
    """Statements putting the two eightbytes of a two-register structure
    `value` in r[0] and r[1], each cut to the bits the ABI defines."""
    (_, b0), (_, b1), _ = PAIR_STRUCTS[ctype.base]
    mask = lambda b: "0xffffffffffffffffULL" if b >= 64 else f"{(1 << b) - 1:#x}ULL"
    return (f"{ctype.base} v = {value}; uint64_t w[2] = {{0, 0}}; __builtin_memcpy(w, &v, sizeof v); "
            f"r[0] = w[0] & {mask(b0)}; r[1] = w[1] & {mask(b1)};")


def run_image(job):
    """Builds, decompiles, translates, runs one (unit, target, opt). Returns
    a result dict with stats and findings."""
    unit, target, opt, work, zword_bin, ninputs, seed, nemu = job
    name = os.path.splitext(os.path.basename(unit))[0]
    tag = f"{name}.{target}.{opt}"
    wd = os.path.join(work, tag)
    os.makedirs(wd, exist_ok=True)
    res = {"unit": unit, "target": target, "opt": opt, "functions": 0, "inputs": 0, "runs": 0,
           "findings": [], "limits": [], "stats": {}}
    source = open(unit).read()
    protos = {p.name: p for p in prototypes(source)}
    # Microsoft x64 returns such a structure in memory.
    if target == "windows" and pair_structs(source):
        return res
    prebuilt = job_image(unit, target, opt)
    if prebuilt:
        # The checked-in image is read several times (symbols, the import,
        # the runner): work from a private copy, so that a checkout or a
        # rebuild of the fixtures meanwhile cannot hand the runner other
        # bytes than the texts were made from.
        image = stable_copy(prebuilt, os.path.join(wd, "image" + os.path.splitext(prebuilt)[1]))
        # A Windows image's types come from the PDB beside it.
        pdb = os.path.splitext(prebuilt)[0] + ".pdb"
        if prebuilt.endswith(".dll") and os.path.exists(pdb):
            stable_copy(pdb, os.path.join(wd, "image.pdb"))
    else:
        image, err = build_image(unit, target, opt, os.path.join(wd, "image"))
        if not image:
            res["limits"].append({"function": "-", "category": "build_error", "detail": err})
            return res
    syms = symbols(image)
    tests = [p for p in protos.values() if p.name in syms]
    res["functions"] = len(tests)
    store = os.path.join(wd, "store")
    shutil.rmtree(store, ignore_errors=True)
    # Import once (with a typed unit's debug information), then decompile
    # each function.
    run([zword_bin, "import", "--store", store, image], TOOL_TIMEOUT)
    types = unit_types(source, target)
    if types is not None:
        # A PE image's types are in the PDB beside it.
        pdb = [image[:-4] + ".pdb"] if image.endswith(".dll") else []
        r = run([zword_bin, "types-load", "--store", store, image, *pdb], TOOL_TIMEOUT)
        try:
            loaded = json.loads(r.stdout).get("status") == "applied"
        except ValueError:
            loaded = False
        if not loaded:
            res["limits"].append({"function": "-", "category": "types_not_loaded",
                                  "detail": (r.stdout + r.stderr)[-500:]})
            return res
        # The text names globals the PDB names, and a DLL's symbols are its
        # exports only. A wrong address here reads other bytes than the
        # machine code does.
        r = run([zword_bin, "types", "--store", store, image, "--kind", "global", "--limit", "200"], TOOL_TIMEOUT)
        try:
            rows = json.loads(r.stdout)["rows"]
        except (ValueError, KeyError):
            rows = []
        for row in rows:
            if row.get("name"):
                syms.setdefault(row["name"], (int(row["key"], 16), row.get("size", 0), "data"))
    units, info = {}, {}

    def prepare(k):
        p = tests[k]
        got, err = zword_text(zword_bin, store, image, p.name)
        if got is None:
            return k, None, {"function": p.name, "category": "no_text", "detail": err}
        text = got["text"]
        partial = re.match(r"\s*// partial: (.*)", text)
        meta = {"status": got["status"], "partial": partial.group(1) if partial else None, "text": text}
        try:
            c, notes = translate(text, p, target, k, protos, syms, got["renames"], types)
            meta["notes"] = notes
        except Finding as f:
            return k, meta, {"function": p.name, "category": f.category, "detail": f.detail, "finding": True}
        except (Limit, zt.TranslationError, ValueError) as e:
            return k, meta, {"function": p.name, "category": "untranslatable", "detail": str(e)}
        cpath = os.path.join(wd, f"text{k}.c")
        with open(cpath, "w") as fh:
            fh.write(c)
        err = compile_unit(cpath, cpath[:-2] + ".o")
        if err:
            return k, meta, {"function": p.name, "category": "compile_error", "detail": err}
        return k, meta, None

    with cf.ThreadPoolExecutor(max_workers=INNER_JOBS) as ex:
        for k, meta, problem in ex.map(prepare, range(len(tests))):
            if meta:
                info[k] = meta
            if problem is None:
                units[k] = meta["text"]
            elif problem.pop("finding", False):
                res["findings"].append({**problem, "text": meta["text"], "partial": meta["partial"]})
            else:
                problem["text"] = meta["text"] if meta else None
                res["limits"].append(problem)
    for meta in info.values():
        res["stats"].setdefault("status", {}).setdefault(meta["status"], 0)
        res["stats"]["status"][meta["status"]] += 1
        for n in meta.get("notes", []):
            res["stats"].setdefault("notes", {}).setdefault(n, 0)
            res["stats"]["notes"][n] += 1
    # The table and the runner.
    vectors = {}
    tab = ["#include \"t1.h\"", *(PAIR_STRUCTS[n][2] for n in pair_structs(source))]
    entries = []
    for k, p in enumerate(tests):
        # Under -ffast-math the text's assumption that compares see no NaN
        # is the source's own: such a text is run on finite inputs. Elsewhere
        # the assumption is the text's claim and NaNs stay.
        nonan = NO_NAN in info.get(k, {}).get("text", "")
        vs = make_inputs(p, ninputs, seed, finite=nonan and opt.endswith("fm"))
        vectors[p.name] = vs
        flat = ", ".join(f"{w:#x}ULL" for v in vs for w in v)
        tab.append(f"static const uint64_t t1in_{k}[] = {{{flat}}};")
        tab.append(invoker(p, target, k))
        if k in units:
            abi = "__attribute__((ms_abi)) " if target == "windows" else ""
            ptypes = ", ".join(q.c() for q in p.params) or "void"
            rdecl = "uint8_t" if p.ret.kind == "b" else p.ret.c()
            tab.append(f"{rdecl} {abi}t1w_{k}({ptypes});")
        text_ref = f"(void *)t1w_{k}" if k in units else "0"
        entries.append(f"    {{\"{p.name}\", {syms[p.name][0]:#x}ULL, {text_ref}, t1i_{k}, {len(p.params)}, "
                       f"'{ret_code(p.ret)}', {len(vs)}, t1in_{k}}},")
    tab.append("const t1_test t1_tests[] = {\n" + "\n".join(entries) + "\n    {0}\n};")
    tab.append(f"const int t1_ntests = {len(tests)};")
    open(os.path.join(wd, "tests.c"), "w").write("\n".join(tab) + "\n")
    exe = os.path.join(wd, "runner")
    cmd = [*cc_runner(), "-O1", "-fno-sanitize=all", "-w", "-I", HERE, "-I", os.path.join(REPLAY, "harness"),
           "-o", exe, os.path.join(HERE, "runner.c"), os.path.join(wd, "tests.c")] + \
          [os.path.join(wd, f"text{k}.o") for k in units]
    r = run(cmd, TOOL_TIMEOUT)
    if r.returncode:
        res["limits"].append({"function": "-", "category": "link_error", "detail": r.stderr[-1500:]})
        return res
    r = run([exe, image, "--native"] if nemu else [exe, image], RUNNER_TIMEOUT)
    if r.returncode:
        res["limits"].append({"function": "-", "category": "runner_error", "detail": (r.stderr or r.stdout)[-800:]})
    native = {}
    stats = res["stats"]
    empty = set()
    outcomes, stopped = {}, {}
    for line in r.stdout.splitlines():
        f = line.split("\t")
        if f[0] == "B":
            # ret, or push rbp; mov rbp, rsp; pop rbp; ret: the code leaves
            # the result registers as the caller had them.
            if f[2].startswith("c3") or f[2].startswith("554889e55dc3"):
                empty.add(f[1])
            continue
        if f[0] == "N":
            native[(f[1], int(f[2]))] = (f[3], f[4])
        elif f[0] == "S":
            s = stats.setdefault("text", {})
            for key, v in zip(("ok", "mismatch", "crash", "stop", "timeout", "unclaimed", "native_fault"), f[2:]):
                s[key] = s.get(key, 0) + int(v)
            res["inputs"] += sum(int(v) for v in f[2:8])
        elif f[0] == "D":
            fn, inp, status, detail = f[1], f[2], f[3], f[4] if len(f) > 4 else ""
            outcomes.setdefault(fn, []).append(f"{inp} {status} {detail}")
            p = protos[fn]
            vec = vectors[fn][int(inp)] if inp.isdigit() else None
            meta = info.get(tests.index(p), {})
            where = {"function": fn, "detail": detail, "input": describe_input(p, vec) if vec else None,
                     "text": meta.get("text"), "partial": meta.get("partial")}
            if status == "stop":
                stats.setdefault("stops", {}).setdefault(detail, 0)
                stats["stops"][detail] += 1
                stopped.setdefault(fn, []).append(detail)
                if detail in ARITHMETIC_STOPS:
                    # zword.h stops on a value the text computed (a zero or
                    # overflowing divisor) where the code ran normally: the
                    # text computes another value.
                    res["findings"].append({**where, "category": "stop_arithmetic"})
                continue
            if status == "unclaimed":
                # A path that returns nothing in a function with a result.
                res["limits"].append({**where, "category": "unclaimed"})
                continue
            if status == "native_fault":
                # The machine code itself faulted: the program broke the
                # corpus contract (or the harness's setup), not the text.
                res["limits"].append({**where, "category": "native_fault", "text": None})
                continue
            if RAW_SYSV and EXTENDED_ARGUMENTS in (meta.get("text") or ""):
                # The text states the assumption the unextended pass breaks.
                res["limits"].append({**where, "category": "assumed_extension"})
                continue
            res["findings"].append({**where, "category": status})
    # A text that stops on every input it ran claims nothing at all.
    for fn, reasons in stopped.items():
        ran = len(vectors[fn]) - sum(1 for o in outcomes.get(fn, []) if " native_fault " in o)
        if len(reasons) == ran:
            meta = info.get(tests.index(protos[fn]), {})
            res["limits"].append({"function": fn, "category": "stop_every_input",
                                  "detail": "; ".join(sorted(set(reasons)))[:300], "text": meta.get("text"),
                                  "partial": meta.get("partial")})
    # Emulator: the first nemu inputs of each function.
    if nemu:
        es = stats.setdefault("emulator", {"ok": 0, "mismatch": 0, "stopped": 0})
        for k, p in enumerate(tests):
            for i in range(min(nemu, len(vectors[p.name]))):
                if (p.name, i) not in native or native[(p.name, i)][0].startswith("fault"):
                    continue
                out, err = emulate(zword_bin, store, image, p, target, vectors[p.name][i])
                if out is None:
                    outcomes.setdefault(p.name, []).append(f"emulator {i} stopped {err[:80]}")
                    es["stopped"] += 1
                    stats.setdefault("emu_stops", {}).setdefault(err[:80], 0)
                    stats["emu_stops"][err[:80]] += 1
                    continue
                diff = compare_emulator(p, native[(p.name, i)], out, vectors[p.name][i])
                outcomes.setdefault(p.name, []).append(f"emulator {i} {' '.join(diff) if diff else 'ok'}")
                if diff:
                    es["mismatch"] += 1
                    res["findings"].append({"function": p.name, "category": "emulator_" + diff[0],
                                            "detail": diff[1], "input": describe_input(p, vectors[p.name][i]),
                                            "text": info.get(k, {}).get("text"),
                                            "partial": info.get(k, {}).get("partial")})
                else:
                    es["ok"] += 1
    res["outcomes"] = {p.name: {"status": info.get(k, {}).get("status") or "no_text", "ran": k in units,
                                "partial": bool(info.get(k, {}).get("partial")),
                                "assumes_extension": EXTENDED_ARGUMENTS in (info.get(k, {}).get("text") or ""),
                                "inputs": len(vectors[p.name]),
                                "lines": sorted(outcomes.get(p.name, []))} for k, p in enumerate(tests)}
    # Under -ffast-math clang deletes a body whose result it may assume is
    # never computed (an infinity or NaN it was told cannot occur): the
    # program broke the fast-math contract; what the code "returns" is the
    # caller's leftover register.
    if opt.endswith("fm"):
        kept_f = []
        for f in res["findings"]:
            if f["function"] in empty:
                res["limits"].append({**f, "category": "fast_math_empty_body"})
            else:
                kept_f.append(f)
        res["findings"] = kept_f
    # Collapse findings: keep the first input per (function, category).
    seen, kept = {}, []
    for f in res["findings"]:
        key = (f["function"], f["category"])
        if key in seen:
            seen[key]["count"] += 1
            continue
        f["count"] = 1
        seen[key] = f
        kept.append(f)
    res["findings"] = kept
    seen, kept_l = {}, []
    for f in res["limits"]:
        key = (f["function"], f["category"])
        if key in seen:
            seen[key]["count"] = seen[key].get("count", 1) + 1
            continue
        seen[key] = f
        kept_l.append(f)
    res["limits"] = kept_l
    res["runs"] = res["inputs"]
    # The image, the texts and the runner stay where something was found.
    shutil.rmtree(store, ignore_errors=True)
    if not KEEP and not kept and not res["limits"]:
        shutil.rmtree(wd, ignore_errors=True)
    return res


def compare_emulator(proto, native, out, vector):
    ret, mem = out
    nret, nchanges = native
    nret = int(nret, 16)
    k = proto.ret.kind
    # The emulator reports one result register: a two-register structure
    # is checked by the runner alone.
    if k not in ("v", "s"):
        if k in ("f", "d"):
            got = int(ret.get("xmm0_low64", "0x0"), 16)
            mask = 0xFFFFFFFF if k == "f" else 0xFFFFFFFFFFFFFFFF
            a, b = got & mask, nret & mask
            exp = 0x7F800000 if k == "f" else 0x7FF0000000000000
            man = 0x7FFFFF if k == "f" else 0xFFFFFFFFFFFFF
            nan = lambda v: (v & exp) == exp and (v & man)
            if a != b and not (nan(a) and nan(b)):
                return "return", f"native={b:x} emulator={a:x}"
        else:
            got = int(ret.get("rax", "0x0"), 16)
            mask = (1 << proto.ret.bits) - 1 if proto.ret.kind != "p" else 0xFFFFFFFFFFFFFFFF
            if (got & mask) != (nret & mask):
                return "return", f"native={nret & mask:x} emulator={got & mask:x}"
    # Final native bytes at every address either side wrote.
    nbytes = {}
    if nchanges != "-":
        for part in nchanges.split(","):
            loc, data = part.split("=")
            data = bytes.fromhex(data)
            if loc[0] == "b":
                slot, off = loc[1:].split("+")
                base = buf_addr(int(slot), 0) + int(off, 16)
            else:
                base = int(loc[1:], 16)
            for i, b in enumerate(data):
                nbytes[base + i] = b
    kind, seed = vector[-2], vector[-1]
    initial = {}

    def initial_byte(addr):
        for s in range(BUF_COUNT):
            lo = buf_addr(s, 0)
            if lo <= addr < lo + BUF_SIZE:
                if s not in initial:
                    initial[s] = fill(kind, seed, s, BUF_SIZE)
                return initial[s][addr - lo]
        return None

    for addr, b in sorted(mem.items()):
        want = nbytes.get(addr)
        if want is None:
            want = initial_byte(addr)
            if want is None:
                continue  # image memory the native run did not change: compared below
        if want != b:
            return "memory", f"{addr:#x} native={want:02x} emulator={b:02x}"
    for addr, b in sorted(nbytes.items()):
        if addr not in mem:
            return "memory", f"{addr:#x} native wrote {b:02x}, the emulator did not"
    return None


def describe_input(proto, vec):
    parts = []
    for p, w in zip(proto.params, vec):
        if p.kind == "f":
            parts.append(f"{struct.unpack('<f', struct.pack('<I', w & 0xFFFFFFFF))[0]!r}f[{w & 0xFFFFFFFF:#x}]")
        elif p.kind == "d":
            parts.append(f"{struct.unpack('<d', struct.pack('<Q', w))[0]!r}[{w:#x}]")
        elif p.kind == "p":
            parts.append(f"buf{(w - BUF_BASE) // BUF_STRIDE}+{(w - BUF_BASE) % BUF_STRIDE:#x}")
        else:
            v = w & ((1 << p.bits) - 1)
            if p.signed and v >> (p.bits - 1):
                v -= 1 << p.bits
            parts.append(str(v))
    return {"args": parts, "fill": vec[-2], "seed": vec[-1]}


def job_image(unit, target, opt):
    """A checked-in fixture image for the unit, if there is one."""
    base = os.path.splitext(unit)[0]
    path = f"{base}.{opt}.{'elf' if target == 'linux' else 'dll'}"
    return path if os.path.dirname(os.path.abspath(unit)) == FIXTURES and os.path.exists(path) else None


# ----------------------------------------------------------------- reports
def summarise(results, out_dir):
    os.makedirs(out_dir, exist_ok=True)
    totals = {"images": 0, "functions": 0, "inputs": 0, "text": {}, "emulator": {}, "stops": {}}
    cats, limits = {}, {}
    with open(os.path.join(out_dir, "findings.jsonl"), "w") as fh:
        for r in results:
            totals["images"] += 1
            totals["functions"] += r["functions"]
            totals["inputs"] += r["inputs"]
            for k in ("text", "emulator"):
                for key, v in r["stats"].get(k, {}).items():
                    totals[k][key] = totals[k].get(key, 0) + v
            for reason, n in r["stats"].get("stops", {}).items():
                totals["stops"][reason] = totals["stops"].get(reason, 0) + n
            for reason, n in r["stats"].get("emu_stops", {}).items():
                key = re.sub(r"0x[0-9a-f]+", "N", reason)
                totals.setdefault("emu_stops", {})[key] = totals.setdefault("emu_stops", {}).get(key, 0) + n
            for key in ("status", "notes"):
                for k, v in r["stats"].get(key, {}).items():
                    totals.setdefault(key, {})[k] = totals.setdefault(key, {}).get(k, 0) + v
            for f in r["findings"]:
                rec = {"unit": os.path.basename(r["unit"]), "target": r["target"], "opt": r["opt"], **f}
                fh.write(json.dumps(rec, sort_keys=True) + "\n")
                key = f["category"] + (" (partial text)" if f.get("partial") else "")
                if NO_NAN in (f.get("text") or ""):
                    key += " (text assumes no NaN)"
                cats[key] = cats.get(key, 0) + 1
            for l in r["limits"]:
                key = f"{l['category']}: {re.sub(r'[0-9a-fx]{4,}', 'N', (l.get('detail') or '')[:70])}"
                limits[key] = limits.get(key, 0) + 1
    with open(os.path.join(out_dir, "limits.jsonl"), "w") as fh:
        for r in results:
            for l in r["limits"]:
                fh.write(json.dumps({"unit": os.path.basename(r["unit"]), "target": r["target"],
                                     "opt": r["opt"], **l}, sort_keys=True) + "\n")
    summary = {"totals": totals, "findings_by_category": cats, "limits": limits}
    with open(os.path.join(out_dir, "summary.json"), "w") as fh:
        json.dump(summary, fh, indent=1, sort_keys=True)
    return summary


def run_jobs(jobs, workers, quiet=False):
    results = []
    with cf.ThreadPoolExecutor(max_workers=workers) as ex:
        for r in ex.map(run_image, jobs):
            results.append(r)
            if quiet:
                continue
            nf = len(r["findings"])
            print(f"{os.path.basename(r['unit'])} {r['target']} {r['opt']}: {r['functions']} functions, "
                  f"{r['inputs']} runs, {nf} findings, {len(r['limits'])} limits", flush=True)
    return results


def default_zword():
    return os.environ.get("ZWORD", "zword")


def file_digest(path):
    with open(path, "rb") as fh:
        return hashlib.sha256(fh.read()).hexdigest()


class FixtureChanged(Exception):
    pass


def stable_copy(source, target):
    """Copy `source` to `target` and return `target`. The source must read
    the same before and after the copy and the copy must hold those bytes;
    otherwise the run stops, never recording a finding or a limit."""
    before = file_digest(source)
    shutil.copyfile(source, target)
    if not before == file_digest(source) == file_digest(target):
        raise FixtureChanged(f"fixture {source} changed during the run "
                             "(another job rewrote the source tree); run again")
    return target


def cmd_run(a):
    global KEEP
    KEEP = getattr(a, "keep", False)
    # zword registers every store it opens under its state directory.
    os.environ.setdefault("ZWORD_STATE_DIR", os.path.join(os.path.abspath(a.out), "state"))
    work = os.path.join(a.out, "work")
    jobs = [(os.path.abspath(u), t, o, work, a.zword, a.inputs, a.seed, a.emulate)
            for u in a.units for t in a.targets.split(",") for o in a.opts.split(",")]
    results = run_jobs(jobs, a.jobs)
    s = summarise(results, a.out)
    print(json.dumps(s, indent=1, sort_keys=True))
    return 0


def cmd_gen(a):
    import gen
    os.makedirs(a.out, exist_ok=True)
    for s in range(a.seed, a.seed + a.count):
        with open(os.path.join(a.out, f"gen{s:05d}.c"), "w") as fh:
            fh.write(gen.Gen(s).program())
    return 0


def cmd_long(a):
    """The hand corpus and generated programs at every level, both targets."""
    first, last = (int(x) for x in a.seeds.split("-"))
    gdir = os.path.join(a.out, "gen")
    os.makedirs(gdir, exist_ok=True)
    import gen
    units = sorted(glob.glob(os.path.join(HERE, "corpus", "*.c"))) if not a.no_corpus else []
    for s in range(first, last + 1):
        path = os.path.join(gdir, f"gen{s:05d}.c")
        with open(path, "w") as fh:
            fh.write(gen.Gen(s).program())
        units.append(path)
    a.units = units
    return cmd_run(a)


KNOWN = os.path.join(FIXTURES, "known.txt")
KNOWN_READABLE = os.path.join(FIXTURES, "known-readable.txt")
KNOWN_RAW = os.path.join(FIXTURES, "known-raw.txt")
FAST_OPTS = ("O0", "O1", "O2")
# GCC builds, for fixtures that ask for them (`/* t1-gcc */`).
GCC_OPTS = ("gO0", "gO1", "gO2")
# Shared objects whose calls go through the PLT, for fixtures that ask for
# them (`/* t1-plt */`).
PLT_OPTS = ("sO0", "sO1", "sO2")


def fast_key(rec):
    return " ".join([os.path.basename(rec["unit"]), rec["target"], rec["opt"], rec["function"], rec["category"]])


def outcome_line(r, fn, o):
    """One line per function and image: the text's status, how many inputs
    ran, the count of each outcome other than `ok`, and a digest of every
    outcome with its detail (input, both results, stop reason, emulator
    result), so any change in what the text does on any input shows."""
    counts = {}
    for line in o["lines"]:
        parts = line.split(" ")
        kind = "emulator_" + parts[2] if parts[0] == "emulator" else parts[1]
        if kind != "emulator_ok":
            counts[kind] = counts.get(kind, 0) + 1
    digest = hashlib.sha256("\n".join(o["lines"]).encode()).hexdigest()[:12]
    status = o["status"] + ("/partial" if o["partial"] else "") + ("" if o["ran"] else "/not-run")
    tally = ",".join(f"{k}={v}" for k, v in sorted(counts.items())) or "all-ok"
    return " ".join(["outcome", os.path.basename(r["unit"]), r["target"], r["opt"], fn, status,
                     f"inputs={o['inputs']}", tally, digest])


def raw_unstated(extended, raw):
    """What the unextended pass changes in a text without the extension
    clause: a finding the extended pass does not have, or an input whose
    outcome (text and emulator) differs from the extended pass's. An input
    the native code faults on unextended is no comparison: the code itself
    rests on the extension there."""
    def key(r):
        return (os.path.basename(r["unit"]), r["target"], r["opt"])

    def by_input(lines):
        inputs = {}
        for line in lines:
            parts = line.split(" ")
            inputs.setdefault(parts[1] if parts[0] == "emulator" else parts[0], []).append(line)
        return inputs

    base = {key(r): r for r in extended}
    out = []
    for r in raw:
        b = base.get(key(r))
        if b is None:
            out.append(f"{' '.join(key(r))}: no extended run")
            continue
        where = {k: r[k] for k in ("unit", "target", "opt")}
        before = {fast_key({**f, **where}) for f in b["findings"]}
        out += ["finding " + fast_key({**f, **where}) for f in r["findings"]
                if fast_key({**f, **where}) not in before]
        for fn, o in r.get("outcomes", {}).items():
            if o.get("assumes_extension"):
                continue
            now = by_input(o["lines"])
            then = by_input(b.get("outcomes", {}).get(fn, {}).get("lines", []))
            for inp in sorted(set(now) | set(then)):
                if any(" native_fault " in line for line in now.get(inp, [])):
                    continue
                if sorted(now.get(inp, [])) != sorted(then.get(inp, [])):
                    out.append(f"{' '.join(key(r))} {fn} input {inp}: {now.get(inp)} vs {then.get(inp)}")
                    break
    return sorted(out)


def cmd_fast(a):
    """The checked-in fixture images: every finding, every harness limit and
    every function's outcome line must be one known.txt lists, and every
    listed one must still occur. With --readable the texts are the
    `--readable` view and the list is known-readable.txt. With --raw the
    System V images of the fixtures that ask for it (`/* t1-raw */`) run
    with narrow arguments not extended (`RAW_SYSV`), against known-raw.txt,
    and a text without the extension clause must have the findings and, on
    every input the native code does not fault on, the outcome of the same
    images run extended: a text that rests on the extension must say so."""
    global RUNNER_TIMEOUT, RAW_SYSV
    known_path = KNOWN_RAW if a.raw else KNOWN_READABLE if a.readable else KNOWN
    if a.readable:
        os.environ["T1_READABLE"] = "1"
    units = sorted(glob.glob(os.path.join(FIXTURES, "*.c")))
    if a.raw:
        if not RAW_SYSV:
            print("--raw needs T1_SYSV_RAW=1 in the environment")
            return 1
        units = [u for u in units if "/* t1-raw */" in open(u).read()]
    work = tempfile.mkdtemp(prefix="difftest-fast-")
    # zword registers every store it opens under its state directory: keep
    # that inside the temporary directory too.
    os.environ["ZWORD_STATE_DIR"] = os.path.join(work, "state")
    RUNNER_TIMEOUT = 120
    extended_results = []
    try:
        def fixture_jobs(where):
            return [(u, t, o, where, a.zword, a.inputs, 1, a.emulate) for u in units
                    for t in (("linux",) if a.raw else ("linux", "windows"))
                    for o in FAST_OPTS + GCC_OPTS + PLT_OPTS if job_image(u, t, o)]
        jobs = fixture_jobs(work)
        if not jobs:
            print("no fixture images; run `difftest.py fixtures`")
            return 1
        if a.raw:
            # The same images with the arguments extended, to compare with.
            RAW_SYSV = False
            try:
                extended_results = run_jobs(fixture_jobs(os.path.join(work, "extended")), a.jobs, quiet=True)
            finally:
                RAW_SYSV = True
        results = run_jobs(jobs, a.jobs, quiet=True)
    finally:
        shutil.rmtree(work, ignore_errors=True)
    got = set()
    runs = 0
    for r in results:
        runs += r["inputs"]
        where = {k: r[k] for k in ("unit", "target", "opt")}
        for f in r["findings"]:
            got.add("finding " + fast_key({**f, **where}))
        for l in r["limits"]:
            got.add("limit " + fast_key({**l, **where}))
        for fn, o in r.get("outcomes", {}).items():
            got.add(outcome_line(r, fn, o))
    if a.raw:
        unstated = raw_unstated(extended_results, results)
        for line in unstated:
            print(f"differs from the extended pass without the extension clause: {line}")
        if unstated and not a.update:
            return 1
    if a.update:
        with open(known_path, "w") as fh:
            fh.write("# What the harness sees on the fixture images (difftest.py fast --update"
                     + (" --readable" if a.readable else "") + (" --raw" if a.raw else "") + "):\n")
            fh.write("# finding|limit unit target opt function category, and per function and image\n")
            fh.write("# outcome unit target opt function status inputs=N <non-ok outcome counts> <digest>\n")
            for line in sorted(got):
                fh.write(line + "\n")
        print(f"{len(got)} entries written to {known_path}")
        return 0
    known = set()
    if os.path.exists(known_path):
        known = {l.strip() for l in open(known_path) if l.strip() and not l.startswith("#")}
    new, gone = sorted(got - known), sorted(known - got)
    print(f"{len(jobs)} images, {runs} runs, {len(got)} known entries")
    for line in new:
        print(f"new: {line}")
        f_kind, unit, target, opt, fn = line.split(" ")[:5]
        for r in results:
            if os.path.basename(r["unit"]) != unit or r["target"] != target or r["opt"] != opt:
                continue
            if f_kind == "outcome":
                for o in r.get("outcomes", {}).get(fn, {}).get("lines", [])[:20]:
                    print("    " + o[:300])
                continue
            for f in r["findings"] + r["limits"]:
                if f["function"] == fn and line.endswith(" " + f["category"]):
                    print("    " + json.dumps({k: v for k, v in f.items() if k != "text"})[:600])
                    print("    " + (f.get("text") or "").replace("\n", "\n    ")[:3000])
    for line in gone:
        print(f"no longer found: {line}")
    if new or gone:
        print("A new entry is a text that changed on some input (or a new harness limit); an entry no longer found "
              "is the old behaviour. Check each, then `python3 -I tools/difftest/difftest.py fast --update "
              + ("--readable " if a.readable else "") + "--zword BIN` rewrites " + os.path.relpath(known_path) + ".")
        return 1
    return 0


def cmd_fixtures(a):
    """Rebuilds the images of tests/fixtures/difftest from its sources."""
    for u in sorted(glob.glob(os.path.join(FIXTURES, "*.c"))):
        pairs = pair_structs(open(u).read())
        gcc = "/* t1-gcc */" in open(u).read()
        plt = "/* t1-plt */" in open(u).read()
        for t in ("linux",) if pairs else ("linux", "windows"):
            for o in FAST_OPTS + (GCC_OPTS if gcc and t == "linux" else ()) + (PLT_OPTS if plt and t == "linux" else ()):
                base = os.path.splitext(u)[0] + f".{o}"
                path, err = build_image(u, t, o, base)
                if not path:
                    print(err)
                    return 1
                for leftover in (base + ".rt.o", base + ".rt.obj", os.path.splitext(u)[0] + ".lib",
                                 os.path.splitext(u)[0] + ".pdb"):
                    if os.path.exists(leftover):
                        os.remove(leftover)
                print(path)
    return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)

    def common(p, inputs, emulate, jobs, opts="O0,O1,O2"):
        p.add_argument("--zword", default=default_zword())
        p.add_argument("--inputs", type=int, default=inputs,
                       help="seeded random inputs per function after the edge walk")
        p.add_argument("--emulate", type=int, default=emulate)
        p.add_argument("--jobs", type=int, default=jobs)
        if opts:
            p.add_argument("--keep", action="store_true", help="keep the work files of clean images")
            p.add_argument("--out", required=True)
            p.add_argument("--targets", default="linux,windows")
            p.add_argument("--opts", default=opts)
            p.add_argument("--seed", type=int, default=1)

    r = sub.add_parser("run", help="run the harness on corpus units")
    r.add_argument("units", nargs="+")
    common(r, 32, 0, int(os.environ.get("T1_JOBS", "4")))
    g = sub.add_parser("gen", help="write random programs")
    g.add_argument("--seed", type=int, default=1)
    g.add_argument("--count", type=int, default=1)
    g.add_argument("--out", required=True)
    lg = sub.add_parser("long", help="the corpus and generated programs, every level")
    lg.add_argument("--seeds", default="1-400")
    lg.add_argument("--no-corpus", action="store_true")
    common(lg, 32, 4, int(os.environ.get("T1_JOBS", str(os.cpu_count() or 4))), "O0,O1,O2,O1fm,O2fm")
    f = sub.add_parser("fast", help="the checked-in fixtures against known.txt (cargo test)")
    f.add_argument("--update", action="store_true")
    f.add_argument("--readable", action="store_true",
                   help="run the --readable texts, against known-readable.txt")
    f.add_argument("--raw", action="store_true",
                   help="System V narrow arguments not extended (T1_SYSV_RAW=1), against known-raw.txt")
    common(f, 8, 2, int(os.environ.get("T1_JOBS", "2")), None)
    sub.add_parser("fixtures", help="rebuild the fixture images")
    a = ap.parse_args()
    return {"run": cmd_run, "gen": cmd_gen, "long": cmd_long, "fast": cmd_fast, "fixtures": cmd_fixtures}[a.cmd](a)


if __name__ == "__main__":
    sys.exit(main())
