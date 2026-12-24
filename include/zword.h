/* zword.h: zword's C-like pseudocode as compilable C.
 *
 * zword prints C with fixed-width semantics (docs/pseudocode-semantics.md):
 * every value is an N-bit unsigned integer `uintN_t` (`bool` for one bit),
 * infix operators appear only where C computes the exact N-bit result, and
 * every other operation is an intrinsic whose name carries the operation and
 * the widths. A register name stands for that register's value at function
 * entry; `vN` are the function's variables.
 *
 * This header gives those names meaning so the text compiles and runs:
 *
 *  - the fixed-width types, `flags_t` and the `INTn_MIN` spellings;
 *  - entry-value variables for every register name the text may read
 *    (x86-64 and AArch64), filled by zr_shim_enter() before the call;
 *  - width-generic helpers zw_* for the intrinsic families whose names
 *    carry widths (`__rotate_left32`, `__extract64_8_at8`,
 *    `__flags_x86_subtract_subtract64`, `__x86_cond_ne`, ...). A name maps
 *    to its helper by a rule of its spelling; the replay translator emits one
 *    `#define` per name the text uses (benchmarks/replay/native-replay/
 *    translate.py, ZW_FAMILIES), so the header needs no list of widths;
 *  - zw_effect(), the IR effects zword prints as `__kind_fields(reg=value,
 *    ...)` with results read as `.reg` or written to `&reg=var`;
 *  - stops for what zword marks as not expressible: `__opaque`,
 *    `__unknown_continuation`, `__jump_indirect`, unknown values. Reaching
 *    one ends the run with that reason: the text claims nothing there.
 *
 * It is written for the freestanding replay runtime (zr_runtime.h) but uses
 * nothing from it except zr_stop and the entry-state struct. */
#ifndef ZWORD_H
#define ZWORD_H

typedef unsigned char uint8_t;
typedef unsigned short uint16_t;
typedef unsigned int uint32_t;
typedef unsigned long long uint64_t;
typedef signed char int8_t;
typedef short int16_t;
typedef int int32_t;
typedef long long int64_t;
typedef unsigned __int128 zw_u128;
/* The text reads 16 bytes at an address of any alignment through these: a compiler that takes *(uint128_t*)p as aligned uses MOVAPS, which faults. */
typedef zw_u128 uint128_t __attribute__((aligned(1)));
typedef __int128 int128_t __attribute__((aligned(1)));
typedef unsigned long long uintptr_t;
typedef _Bool bool;
typedef unsigned long long flags_t;
#define true 1
#define false 0
#define INT8_MIN (-128)
#define INT16_MIN (-32768)
#define INT32_MIN (-2147483647 - 1)
#define INT64_MIN (-9223372036854775807LL - 1)
#define INT128_MIN ((int128_t)((uint128_t)1 << 127))

#define __u128(hi, lo) ((((zw_u128)(uint64_t)(hi)) << 64) | (uint64_t)(lo))

/* A System V result in two registers (a structure of two eightbytes, or a
   128-bit integer), one member per register, each holding its bits. */
typedef struct { uint64_t rax, rdx; } zw_rax_rdx;
typedef struct { zw_u128 xmm0, xmm1; } zw_xmm0_xmm1;
typedef struct { uint64_t rax; zw_u128 xmm0; } zw_rax_xmm0;

/* ------------------------------------------------------- entry registers */
static uint64_t rax, rcx, rdx, rbx, rsp, rbp, rsi, rdi, r8, r9, r10, r11, r12, r13, r14, r15;
static uint64_t rip, fs_base, gs_base, rflags;
static bool df; /* direction flag at entry: clear, as the ABIs require */
static flags_t flags;
static uint128_t xmm0, xmm1, xmm2, xmm3, xmm4, xmm5, xmm6, xmm7, xmm8, xmm9, xmm10, xmm11, xmm12,
    xmm13, xmm14, xmm15;
static uint64_t x0, x1, x2, x3, x4, x5, x6, x7, x8, x9, x10, x11, x12, x13, x14, x15, x16, x17, x18,
    x19, x20, x21, x22, x23, x24, x25, x26, x27, x28, x29, x30, sp, pc;
static flags_t nzcv;
static uint64_t tpidr_el0, tpidrro_el0;
/* AArch64 floating-point state at entry. The replay harness zeroes the
 * vector registers in both runs and enters with FPCR and FPSR clear. */
static uint64_t fpcr, fpsr;
/* x86 MXCSR at entry, as zword's text names it: the control fields
 * (`mxcsr`, the processor's default 0x1f80: every exception masked, round
 * to nearest) and the exception flags (`mxcsr_status`, clear). */
static uint64_t mxcsr = 0x1f80, mxcsr_status;
static uint128_t v0, v1, v2, v3, v4, v5, v6, v7, v8, v9, v10, v11, v12, v13, v14, v15, v16, v17, v18, v19,
    v20, v21, v22, v23, v24, v25, v26, v27, v28, v29, v30, v31;

static void zr_shim_enter(void) {
    const zr_u64 *g = zr_entry.gpr;
#if defined(__x86_64__)
    rax = g[0], rcx = g[1], rdx = g[2], rbx = g[3], rsp = g[4], rbp = g[5], rsi = g[6], rdi = g[7];
    r8 = g[8], r9 = g[9], r10 = g[10], r11 = g[11], r12 = g[12], r13 = g[13], r14 = g[14], r15 = g[15];
    rip = zr_entry.pc, fs_base = zr_entry.fs_base, gs_base = zr_entry.gs_base;
#else
    uint64_t *x[31] = {&x0, &x1, &x2, &x3, &x4, &x5, &x6, &x7, &x8, &x9, &x10, &x11, &x12, &x13, &x14, &x15,
                       &x16, &x17, &x18, &x19, &x20, &x21, &x22, &x23, &x24, &x25, &x26, &x27, &x28, &x29, &x30};
    for (int i = 0; i < 31; i++) *x[i] = g[i];
    sp = g[31], pc = zr_entry.pc;
#endif
}

/* --------------------------------------------------------- value helpers */
static inline zw_u128 zw_mask(int bits) {
    return bits >= 128 ? ~(zw_u128)0 : (((zw_u128)1 << bits) - 1);
}
static inline zw_u128 zw_sign(int bits, zw_u128 v) {
    v &= zw_mask(bits);
    if (bits < 128 && (v >> (bits - 1)) & 1) v |= ~zw_mask(bits);
    return v;
}
/* 128-bit unsigned division by shift and subtract (no runtime library). */
static zw_u128 zw_udivmod(zw_u128 n, zw_u128 d, zw_u128 *rem) {
    zw_u128 q = 0, r = 0;
    for (int i = 127; i >= 0; i--) {
        r = (r << 1) | ((n >> i) & 1);
        if (r >= d) {
            r -= d;
            q |= (zw_u128)1 << i;
        }
    }
    if (rem) *rem = r;
    return q;
}
static unsigned zw_count_mod(zw_u128 count, int bits) {
    zw_u128 r;
    zw_udivmod(count, (zw_u128)bits, &r);
    return (unsigned)r;
}

enum {
    ZW_OP_ADD, ZW_OP_SUBTRACT, ZW_OP_MULTIPLY, ZW_OP_XOR, ZW_OP_AND, ZW_OP_OR, ZW_OP_SHIFT_LEFT,
    ZW_OP_SHIFT_RIGHT, ZW_OP_SHIFT_ARITHMETIC_RIGHT, ZW_OP_ROTATE_RIGHT, ZW_OP_X86_SHIFT_LEFT,
    ZW_OP_X86_SHIFT_RIGHT, ZW_OP_X86_SHIFT_ARITHMETIC_RIGHT, ZW_OP_ROTATE_LEFT, ZW_OP_X86_BIT_FIELD_EXTRACT,
    ZW_OP_X86_ZERO_HIGH_BITS, ZW_OP_BIT_DEPOSIT, ZW_OP_BIT_EXTRACT
};

/* The IR's binary operators (src/ir.rs BinaryOp) at `bits`. Plain shifts
 * and rotates are width-limited: a count at or above the width gives zero
 * (sign fill for the arithmetic shift); rotates take the count modulo the
 * width; the x86 shifts mask the count to 6 bits at 64 and 5 bits
 * otherwise first. */
static zw_u128 zw_bin(int op, int bits, zw_u128 a, zw_u128 b) {
    zw_u128 m = zw_mask(bits), r = 0;
    a &= m;
    zw_u128 count = b;
    switch (op) {
    case ZW_OP_ADD: r = a + b; break;
    case ZW_OP_SUBTRACT: r = a - b; break;
    case ZW_OP_MULTIPLY: r = a * b; break;
    case ZW_OP_XOR: r = a ^ b; break;
    case ZW_OP_AND: r = a & b; break;
    case ZW_OP_OR: r = a | b; break;
    case ZW_OP_X86_SHIFT_LEFT: count &= bits == 64 ? 63 : 31; /* fall through */
    case ZW_OP_SHIFT_LEFT: r = count >= (zw_u128)bits ? 0 : a << (int)count; break;
    case ZW_OP_X86_SHIFT_RIGHT: count &= bits == 64 ? 63 : 31; /* fall through */
    case ZW_OP_SHIFT_RIGHT: r = count >= (zw_u128)bits ? 0 : a >> (int)count; break;
    case ZW_OP_X86_SHIFT_ARITHMETIC_RIGHT: count &= bits == 64 ? 63 : 31; /* fall through */
    case ZW_OP_SHIFT_ARITHMETIC_RIGHT: {
        zw_u128 s = zw_sign(bits, a);
        int c = count >= (zw_u128)bits ? bits - 1 : (int)count;
        r = (zw_u128)((int128_t)s >> c);
        break;
    }
    case ZW_OP_ROTATE_RIGHT: {
        int c = (int)zw_count_mod(count, bits);
        r = c ? (a >> c) | (a << (bits - c)) : a;
        break;
    }
    case ZW_OP_ROTATE_LEFT: {
        int c = (int)zw_count_mod(count, bits);
        r = c ? (a << c) | (a >> (bits - c)) : a;
        break;
    }
    case ZW_OP_X86_BIT_FIELD_EXTRACT: {
        int start = (int)(b & 0xff), len = (int)((b >> 8) & 0xff);
        if (start >= bits || len == 0) r = 0;
        else r = (a >> start) & zw_mask(len > 127 ? 127 : len);
        break;
    }
    case ZW_OP_X86_ZERO_HIGH_BITS: {
        int n = (int)(b & 0xff);
        r = n >= bits ? a : a & zw_mask(n);
        break;
    }
    case ZW_OP_BIT_DEPOSIT: {
        int k = 0;
        for (int i = 0; i < bits; i++)
            if ((b >> i) & 1) r |= ((a >> k++) & 1) << i;
        break;
    }
    case ZW_OP_BIT_EXTRACT: {
        int k = 0;
        for (int i = 0; i < bits; i++)
            if ((b >> i) & 1) r |= ((a >> i) & 1) << k++;
        break;
    }
    default: zr_stop("zw_bin operator");
    }
    return r & m;
}

enum { ZW_PRED_EQ, ZW_PRED_NE, ZW_PRED_ULT, ZW_PRED_ULE, ZW_PRED_UGT, ZW_PRED_UGE, ZW_PRED_SLT, ZW_PRED_SLE,
       ZW_PRED_SGT, ZW_PRED_SGE };
static bool zw_cmp(int pred, int bits, zw_u128 a, zw_u128 b) {
    zw_u128 m = zw_mask(bits);
    a &= m, b &= m;
    int128_t sa = (int128_t)zw_sign(bits, a), sb = (int128_t)zw_sign(bits, b);
    switch (pred) {
    case ZW_PRED_EQ: return a == b;
    case ZW_PRED_NE: return a != b;
    case ZW_PRED_ULT: return a < b;
    case ZW_PRED_ULE: return a <= b;
    case ZW_PRED_UGT: return a > b;
    case ZW_PRED_UGE: return a >= b;
    case ZW_PRED_SLT: return sa < sb;
    case ZW_PRED_SLE: return sa <= sb;
    case ZW_PRED_SGT: return sa > sb;
    default: return sa >= sb;
    }
}
static zw_u128 zw_not(int bits, zw_u128 a) { return ~a & zw_mask(bits); }
static zw_u128 zw_neg(int bits, zw_u128 a) { return (0 - a) & zw_mask(bits); }
static zw_u128 zw_zext(int from, int bits, zw_u128 a) { return a & zw_mask(from) & zw_mask(bits); }
static zw_u128 zw_sext(int from, int bits, zw_u128 a) { return zw_sign(from, a) & zw_mask(bits); }
/* Bits lo .. lo+bits of a `from`-bit value. */
static zw_u128 zw_extract(int from, int bits, int lo, zw_u128 a) {
    return ((a & zw_mask(from)) >> lo) & zw_mask(bits);
}
/* `into` with bits lo .. lo+width replaced by v. */
static zw_u128 zw_insert(int width, int bits, int lo, zw_u128 into, zw_u128 v) {
    zw_u128 field = zw_mask(width) << lo;
    return ((into & ~field) | ((v << lo) & field)) & zw_mask(bits);
}
static zw_u128 zw_load(int bits, zw_u128 addr) {
    if (bits % 8) zr_stop("load of a width that is not whole bytes");
    zw_u128 v = 0;
    const unsigned char *p = (const unsigned char *)(uintptr_t)(uint64_t)addr;
    for (int i = 0; i < bits / 8; i++) v |= (zw_u128)p[i] << (8 * i);
    return v;
}
static void zw_store(int bits, zw_u128 addr, zw_u128 v) {
    if (bits % 8) zr_stop("store of a width that is not whole bytes");
    unsigned char *p = (unsigned char *)(uintptr_t)(uint64_t)addr;
    for (int i = 0; i < bits / 8; i++) p[i] = (unsigned char)(v >> (8 * i));
}
static zw_u128 zw_bswap(int lane, int bits, zw_u128 a) {
    zw_u128 r = 0;
    for (int base = 0; base < bits; base += lane)
        for (int i = 0; i < lane / 8; i++)
            r |= ((a >> (base + 8 * i)) & 0xff) << (base + lane - 8 - 8 * i);
    return r & zw_mask(bits);
}
static zw_u128 zw_clz(int bits, zw_u128 a) {
    int n = 0;
    for (int i = bits - 1; i >= 0 && !((a >> i) & 1); i--) n++;
    return (zw_u128)n;
}
/* High half of the 2*bits product of two bits-wide operands. */
static zw_u128 zw_mulh(int is_signed, int bits, zw_u128 a, zw_u128 b) {
    if (bits > 64) zr_stop("multiply high above 64 bits");
    if (is_signed) {
        int128_t p = (int128_t)(int64_t)(uint64_t)zw_sign(bits, a) * (int128_t)(int64_t)(uint64_t)zw_sign(bits, b);
        return ((zw_u128)p >> bits) & zw_mask(bits);
    }
    zw_u128 p = (a & zw_mask(bits)) * (b & zw_mask(bits));
    return (p >> bits) & zw_mask(bits);
}
static zw_u128 zw_repeat(int lane, int bits, zw_u128 a) {
    zw_u128 r = 0;
    for (int i = 0; i < bits; i += lane) r |= (a & zw_mask(lane)) << i;
    return r;
}

/* ------------------------------------------------------------------ flags */
/* x86 flags are an EFLAGS image (CF 0, PF 2, AF 4, ZF 6, SF 7, OF 11);
 * AArch64 flags an NZCV image (N 31, Z 30, C 29, V 28) tagged by bit 63. */
#define ZW_A64_TAG (1ULL << 63)
enum { ZW_RULE_AARCH64_ADD, ZW_RULE_AARCH64_SUBTRACT, ZW_RULE_AARCH64_ADD_CARRY, ZW_RULE_AARCH64_SUBTRACT_CARRY,
       ZW_RULE_AARCH64_LOGIC, ZW_RULE_ARM32_ADD, ZW_RULE_ARM32_SUBTRACT, ZW_RULE_ARM32_LOGIC_KEEP_CV,
       ZW_RULE_ARM32_LOGIC_CLEAR_C, ZW_RULE_ARM32_LOGIC_SET_C, ZW_RULE_X86_ADD, ZW_RULE_X86_SUBTRACT,
       ZW_RULE_X86_ADD_CARRY, ZW_RULE_X86_SUBTRACT_BORROW, ZW_RULE_X86_LOGIC, ZW_RULE_X86_INCREMENT,
       ZW_RULE_X86_DECREMENT, ZW_RULE_X86_SHIFT, ZW_RULE_X86_SIGNED_MULTIPLY, ZW_RULE_X86_ROTATE,
       ZW_RULE_X86_ANDN, ZW_RULE_X86_BLSI, ZW_RULE_X86_BLSR, ZW_RULE_X86_BLSMSK, ZW_RULE_X86_BEXTR,
       ZW_RULE_X86_BZHI, ZW_RULE_X86_STORE_AH };

static int zw_parity8(zw_u128 r) {
    unsigned v = (unsigned)(r & 0xff);
    v ^= v >> 4;
    v ^= v >> 2;
    v ^= v >> 1;
    return !(v & 1);
}
static flags_t zw_x86_szp(int bits, zw_u128 r) {
    r &= zw_mask(bits);
    return (flags_t)((zw_parity8(r) << 2) | ((r == 0) << 6) | ((int)((r >> (bits - 1)) & 1) << 7));
}
static flags_t zw_a64_nz(int bits, zw_u128 r) {
    r &= zw_mask(bits);
    return ZW_A64_TAG | ((flags_t)((r >> (bits - 1)) & 1) << 31) | ((flags_t)(r == 0) << 30);
}

/* `__flags_<rule>_<op><bits>(a, b[, prev])`: the flags an operation sets by
 * the IR's FlagRule (src/ir.rs). args[1..n]. */
static flags_t zw_flags(int rule, int op, int bits, zr_u64 n, const zw_u128 *args) {
    zw_u128 m = zw_mask(bits), a = args[1] & m, b = n > 1 ? args[2] & m : 0;
    flags_t prev = n > 2 ? (flags_t)args[3] : 0;
    int cin = (int)(prev & 1);
    zw_u128 r;
    flags_t f;
    switch (rule) {
    case ZW_RULE_X86_ADD:
    case ZW_RULE_X86_ADD_CARRY:
    case ZW_RULE_X86_INCREMENT: {
        zw_u128 c = rule == ZW_RULE_X86_ADD_CARRY ? (zw_u128)cin : 0;
        r = (a + b + c) & m;
        int cf = bits < 128 ? (int)(((a + b + c) >> bits) & 1) : (r < a || (c && r == a));
        f = zw_x86_szp(bits, r) | (flags_t)(((a ^ b ^ r) >> 4) & 1) << 4;
        f |= (flags_t)((((a ^ r) & (b ^ r)) >> (bits - 1)) & 1) << 11;
        f |= rule == ZW_RULE_X86_INCREMENT ? (prev & 1) : (flags_t)cf;
        return f;
    }
    case ZW_RULE_X86_SUBTRACT:
    case ZW_RULE_X86_SUBTRACT_BORROW:
    case ZW_RULE_X86_DECREMENT: {
        zw_u128 c = rule == ZW_RULE_X86_SUBTRACT_BORROW ? (zw_u128)cin : 0;
        r = (a - b - c) & m;
        int cf = a < b + c || (c && b == m);
        f = zw_x86_szp(bits, r) | (flags_t)(((a ^ b ^ r) >> 4) & 1) << 4;
        f |= (flags_t)((((a ^ b) & (a ^ r)) >> (bits - 1)) & 1) << 11;
        f |= rule == ZW_RULE_X86_DECREMENT ? (prev & 1) : (flags_t)cf;
        return f;
    }
    case ZW_RULE_X86_LOGIC:
        r = zw_bin(op, bits, a, b);
        return zw_x86_szp(bits, r);
    case ZW_RULE_X86_SHIFT: {
        int count = (int)(b & (bits == 64 ? 63 : 31));
        if (count == 0) return prev;
        r = zw_bin(op, bits, a, (zw_u128)count);
        f = zw_x86_szp(bits, r);
        int cf;
        if (op == ZW_OP_X86_SHIFT_LEFT || op == ZW_OP_SHIFT_LEFT)
            cf = count <= bits ? (int)((a >> (bits - count)) & 1) : 0;
        else if (op == ZW_OP_X86_SHIFT_RIGHT || op == ZW_OP_SHIFT_RIGHT)
            cf = count <= bits ? (int)((a >> (count - 1)) & 1) : 0;
        else
            cf = (int)((zw_sign(bits, a) >> (count - 1 < bits ? count - 1 : bits - 1)) & 1);
        f |= (flags_t)cf;
        if (count == 1) {
            int of;
            if (op == ZW_OP_X86_SHIFT_LEFT || op == ZW_OP_SHIFT_LEFT) of = (int)((r >> (bits - 1)) & 1) ^ cf;
            else if (op == ZW_OP_X86_SHIFT_RIGHT || op == ZW_OP_SHIFT_RIGHT) of = (int)((a >> (bits - 1)) & 1);
            else of = 0;
            f |= (flags_t)of << 11;
        }
        return f;
    }
    case ZW_RULE_X86_SIGNED_MULTIPLY: {
        if (bits > 64) zr_stop("signed multiply flags above 64 bits");
        int128_t p = (int128_t)(int64_t)(uint64_t)zw_sign(bits, a) * (int128_t)(int64_t)(uint64_t)zw_sign(bits, b);
        int fits = (int128_t)zw_sign(bits, (zw_u128)p) == p;
        return fits ? 0 : (1 | (1 << 11));
    }
    case ZW_RULE_X86_ROTATE: {
        int count = (int)(b & (bits == 64 ? 63 : 31));
        if (count == 0) return prev;
        r = zw_bin(op, bits, a, (zw_u128)count);
        f = prev & ~(flags_t)(1 | (1 << 11));
        int cf = op == ZW_OP_ROTATE_LEFT ? (int)(r & 1) : (int)((r >> (bits - 1)) & 1);
        f |= (flags_t)cf;
        if ((count % bits) == 1 || count == 1) {
            int of = op == ZW_OP_ROTATE_LEFT ? (int)((r >> (bits - 1)) & 1) ^ cf
                                             : (int)(((r >> (bits - 1)) ^ (r >> (bits - 2))) & 1);
            f |= (flags_t)of << 11;
        }
        return f;
    }
    case ZW_RULE_X86_ANDN:
        r = (~a & b) & m;
        return zw_x86_szp(bits, r) & ~(flags_t)(1 << 2);
    case ZW_RULE_AARCH64_ADD:
    case ZW_RULE_AARCH64_ADD_CARRY: {
        zw_u128 c = rule == ZW_RULE_AARCH64_ADD_CARRY ? (zw_u128)((prev >> 29) & 1) : 0;
        r = (a + b + c) & m;
        f = zw_a64_nz(bits, r);
        f |= (flags_t)(((a + b + c) >> bits) & 1) << 29;
        f |= (flags_t)((((a ^ r) & (b ^ r)) >> (bits - 1)) & 1) << 28;
        return f;
    }
    case ZW_RULE_AARCH64_SUBTRACT:
    case ZW_RULE_AARCH64_SUBTRACT_CARRY: {
        /* a + ~b + carry, carry 1 for a plain subtraction. */
        zw_u128 c = rule == ZW_RULE_AARCH64_SUBTRACT_CARRY ? (zw_u128)((prev >> 29) & 1) : 1;
        zw_u128 nb = ~b & m;
        zw_u128 full = a + nb + c;
        r = full & m;
        f = zw_a64_nz(bits, r);
        f |= (flags_t)((full >> bits) & 1) << 29;
        f |= (flags_t)((((a ^ b) & (a ^ r)) >> (bits - 1)) & 1) << 28;
        return f;
    }
    case ZW_RULE_AARCH64_LOGIC:
        r = zw_bin(op, bits, a, b);
        return zw_a64_nz(bits, r);
    default:
        zr_stop("flag rule not in zword.h");
    }
}

enum { ZW_FLAG_CARRY, ZW_FLAG_PARITY, ZW_FLAG_ADJUST, ZW_FLAG_ZERO, ZW_FLAG_SIGN, ZW_FLAG_OVERFLOW, ZW_FLAG_NEGATIVE };
static bool zw_flag(int which, flags_t f) {
    if (f & ZW_A64_TAG) {
        switch (which) {
        case ZW_FLAG_NEGATIVE: case ZW_FLAG_SIGN: return (f >> 31) & 1;
        case ZW_FLAG_ZERO: return (f >> 30) & 1;
        case ZW_FLAG_CARRY: return (f >> 29) & 1;
        case ZW_FLAG_OVERFLOW: return (f >> 28) & 1;
        default: zr_stop("AArch64 flag without an x86 meaning");
        }
    }
    switch (which) {
    case ZW_FLAG_CARRY: return f & 1;
    case ZW_FLAG_PARITY: return (f >> 2) & 1;
    case ZW_FLAG_ADJUST: return (f >> 4) & 1;
    case ZW_FLAG_ZERO: return (f >> 6) & 1;
    case ZW_FLAG_SIGN: case ZW_FLAG_NEGATIVE: return (f >> 7) & 1;
    default: return (f >> 11) & 1;
    }
}
enum { ZW_CC_O, ZW_CC_NO, ZW_CC_B, ZW_CC_AE, ZW_CC_E, ZW_CC_NE, ZW_CC_BE, ZW_CC_A, ZW_CC_S, ZW_CC_NS, ZW_CC_P,
       ZW_CC_NP, ZW_CC_L, ZW_CC_GE, ZW_CC_LE, ZW_CC_G };
static bool zw_x86_cond(int cc, flags_t f) {
    int cf = f & 1, pf = (f >> 2) & 1, zf = (f >> 6) & 1, sf = (f >> 7) & 1, of = (f >> 11) & 1;
    int r;
    switch (cc >> 1) {
    case 0: r = of; break;
    case 1: r = cf; break;
    case 2: r = zf; break;
    case 3: r = cf | zf; break;
    case 4: r = sf; break;
    case 5: r = pf; break;
    case 6: r = sf != of; break;
    default: r = zf | (sf != of); break;
    }
    return (cc & 1) ? !r : r;
}
enum { ZW_ACC_EQ, ZW_ACC_NE, ZW_ACC_HS, ZW_ACC_LO, ZW_ACC_MI, ZW_ACC_PL, ZW_ACC_VS, ZW_ACC_VC, ZW_ACC_HI,
       ZW_ACC_LS, ZW_ACC_GE, ZW_ACC_LT, ZW_ACC_GT, ZW_ACC_LE };
static bool zw_arm_cond(int cc, flags_t f) {
    int n = (f >> 31) & 1, z = (f >> 30) & 1, c = (f >> 29) & 1, v = (f >> 28) & 1;
    int r;
    switch (cc >> 1) {
    case 0: r = z; break;
    case 1: r = c; break;
    case 2: r = n; break;
    case 3: r = v; break;
    case 4: r = c && !z; break;
    case 5: r = n == v; break;
    default: r = !z && n == v; break;
    }
    return (cc & 1) ? !r : r;
}

/* ---------------------------------------------------------------- effects */
/* The register state an effect reads and writes, by register name. `set`
 * says which fields the text gave. */
typedef struct {
    uint64_t rax, rcx, rdx, rbx, rsp, rbp, rsi, rdi, r8, r9, r10, r11, r12, r13, r14, r15, flags, df;
    uint64_t x0, x1, x2, x3, x4, x5, x6, x7, x8, x9, x10, x11, x12, x13, x14, x15, x16, x17, x18, x19, x20,
        x21, x22, x23, x24, x25, x26, x27, x28, x29, x30, sp, nzcv;
    /* AArch64 floating-point control and status, and the SIMD registers an
     * effect names (`fpcr=fpcr, v0=..., &v0=v6`). */
    uint64_t fpcr, fpsr;
    zw_u128 v0, v1, v2, v3, v4, v5, v6, v7, v8, v9, v10, v11, v12, v13, v14, v15, v16, v17, v18, v19, v20,
        v21, v22, v23, v24, v25, v26, v27, v28, v29, v30, v31;
    /* The value an operation reads that is no register of its own: the
     * source of an x86 bit count (`src=(uint32_t)v4`, `src=*(uint16_t*)(rcx + 8)`)
     * or of an SSE operation, 128 bits of it for a packed one. */
    zw_u128 src;
    /* x86 SSE registers and the MXCSR state an effect names: `mxcsr` holds
     * the control fields (bits 6-15), `mxcsr_status` the exception flags
     * (bits 0-5). */
    zw_u128 xmm0, xmm1, xmm2, xmm3, xmm4, xmm5, xmm6, xmm7, xmm8, xmm9, xmm10, xmm11, xmm12, xmm13, xmm14,
        xmm15;
    uint64_t mxcsr, mxcsr_status;
    zw_u128 set;
} zw_state;
enum { ZW_rax, ZW_rcx, ZW_rdx, ZW_rbx, ZW_rsp, ZW_rbp, ZW_rsi, ZW_rdi, ZW_r8, ZW_r9, ZW_r10, ZW_r11, ZW_r12,
       ZW_r13, ZW_r14, ZW_r15, ZW_flags, ZW_df, ZW_x0, ZW_x1, ZW_x2, ZW_x3, ZW_x4, ZW_x5, ZW_x6, ZW_x7, ZW_x8, ZW_x9,
       ZW_x10, ZW_x11, ZW_x12, ZW_x13, ZW_x14, ZW_x15, ZW_x16, ZW_x17, ZW_x18, ZW_x19, ZW_x20, ZW_x21, ZW_x22,
       ZW_x23, ZW_x24, ZW_x25, ZW_x26, ZW_x27, ZW_x28, ZW_x29, ZW_x30, ZW_sp, ZW_nzcv, ZW_fpcr, ZW_fpsr,
       ZW_v0, ZW_v1, ZW_v2, ZW_v3, ZW_v4, ZW_v5, ZW_v6, ZW_v7, ZW_v8, ZW_v9, ZW_v10, ZW_v11, ZW_v12, ZW_v13,
       ZW_v14, ZW_v15, ZW_v16, ZW_v17, ZW_v18, ZW_v19, ZW_v20, ZW_v21, ZW_v22, ZW_v23, ZW_v24, ZW_v25, ZW_v26,
       ZW_v27, ZW_v28, ZW_v29, ZW_v30, ZW_v31, ZW_src, ZW_xmm0, ZW_xmm1, ZW_xmm2, ZW_xmm3, ZW_xmm4, ZW_xmm5,
       ZW_xmm6, ZW_xmm7, ZW_xmm8, ZW_xmm9, ZW_xmm10, ZW_xmm11, ZW_xmm12, ZW_xmm13, ZW_xmm14, ZW_xmm15, ZW_mxcsr,
       ZW_mxcsr_status };
#define ZW_HAS(reg) ((zw_u128)1 << ZW_##reg)

static int zw_starts(const char *s, const char *prefix) {
    while (*prefix)
        if (*s++ != *prefix++) return 0;
    return 1;
}
static int zw_has(const char *s, const char *part) {
    for (; *s; s++)
        if (zw_starts(s, part)) return 1;
    return 0;
}
static int zw_is(const char *s, const char *whole) {
    while (*whole)
        if (*s++ != *whole++) return 0;
    return *s == 0;
}
/* The width an effect's name gives: the number after the first `bits`
 * that is followed by one (`reverse_bits_bits64` is 64). */
static int zw_bits_of(const char *s) {
    for (; *s; s++)
        if (zw_starts(s, "bits") && s[4] >= '0' && s[4] <= '9') {
            int v = 0;
            for (s += 4; *s >= '0' && *s <= '9'; s++) v = v * 10 + (*s - '0');
            return v;
        }
    return 0;
}
/* The operand the text gave besides the implicit registers: its value
 * (`src=*(uint32_t*)(rbp - 0x10)`, `src=(uint8_t)(rcx >> 8)`), or the one
 * general register it names. */
static uint64_t zw_operand(zw_state s, zw_u128 implicit) {
    zw_u128 other = s.set & ~(zw_u128)implicit;
    if (other == ZW_HAS(src)) return (uint64_t)s.src;
    if (!other || (other & (other - 1))) zr_stop("effect operand is not one register");
    const uint64_t *regs = &s.rax;
    for (int i = 0; i < 17; i++)
        if (other == ((zw_u128)1 << i)) return regs[i];
    zr_stop("effect operand");
}

#if defined(__aarch64__)
/* AArch64 pointer authentication (FEAT_PAuth), the effects zword prints as
 * `__aarch64_pointer_auth_<key>_<op>(...)` with key ia, ib, da or db and op
 * sign, authenticate or strip (docs/pseudocode-semantics.md, "AArch64").
 * Keys are per-process system state, so the only exact meaning is the
 * instruction's own: it runs here, on the executing thread's keys, through
 * x17 (pointer) and x16 (modifier). A failed authentication stops the run:
 * the hardware traps (FEAT_FPAC) or yields a pointer that faults when used,
 * and the text claims the authenticated pointer.
 *
 * The text lists the pointer register and the modifier register, if any:
 * sp for the SP forms, another general register for the register forms.
 * With two general registers listed, each is computed as the pointer with
 * the other as modifier, so the field the text reads (`.x30`, `.x17`, ...)
 * is the instruction's result. One general register alone is the
 * zero-modifier form (PACIZA, AUTIBZ, ...) or a strip. */
static uint64_t zw_a64_pac(int key, int op, uint64_t pointer, uint64_t modifier) {
    register uint64_t x17 __asm__("x17") = pointer;
    register uint64_t x16 __asm__("x16") = modifier;
    /* 0xdac10000 | opcode << 10 | Rn << 5 | Rd, Rd = x17, Rn = x16; XPAC*
     * with Rn = 31. */
    switch (op * 4 + key) {
    case 0: __asm__ volatile(".inst 0xdac10211" : "+r"(x17) : "r"(x16)); break; /* pacia */
    case 1: __asm__ volatile(".inst 0xdac10611" : "+r"(x17) : "r"(x16)); break; /* pacib */
    case 2: __asm__ volatile(".inst 0xdac10a11" : "+r"(x17) : "r"(x16)); break; /* pacda */
    case 3: __asm__ volatile(".inst 0xdac10e11" : "+r"(x17) : "r"(x16)); break; /* pacdb */
    case 4: __asm__ volatile(".inst 0xdac11211" : "+r"(x17) : "r"(x16)); break; /* autia */
    case 5: __asm__ volatile(".inst 0xdac11611" : "+r"(x17) : "r"(x16)); break; /* autib */
    case 6: __asm__ volatile(".inst 0xdac11a11" : "+r"(x17) : "r"(x16)); break; /* autda */
    case 7: __asm__ volatile(".inst 0xdac11e11" : "+r"(x17) : "r"(x16)); break; /* autdb */
    case 8: case 9: __asm__ volatile(".inst 0xdac143f1" : "+r"(x17)); break;     /* xpaci */
    default: __asm__ volatile(".inst 0xdac147f1" : "+r"(x17)); break;            /* xpacd */
    }
    return x17;
}
/* `op` 0 sign, 1 authenticate, 2 strip, without trapping: an
 * authentication succeeds exactly when signing the stripped pointer under
 * the same key and modifier gives the pointer back (that is the check AUT*
 * makes), and its result is then the stripped pointer. Returns 0 for a
 * failed authentication. */
static int zw_a64_pac_checked(int key, int op, uint64_t pointer, uint64_t modifier, uint64_t *out) {
    if (op != 1) {
        *out = zw_a64_pac(key, op, pointer, modifier);
        return 1;
    }
    uint64_t stripped = zw_a64_pac(key, 2, pointer, 0);
    if (zw_a64_pac(key, 0, stripped, modifier) != pointer) return 0;
    *out = stripped;
    return 1;
}
static zw_state zw_a64_pointer_auth(const char *name, zw_state s) {
    const char *rest = name + sizeof("aarch64_pointer_auth_") - 1;
    int key = zw_starts(rest, "ia_") ? 0 : zw_starts(rest, "ib_") ? 1 : zw_starts(rest, "da_") ? 2
            : zw_starts(rest, "db_") ? 3 : -1;
    if (key < 0) zr_stop(name);
    rest += 3;
    int op = zw_starts(rest, "sign") ? 0 : zw_starts(rest, "authenticate") ? 1 : zw_starts(rest, "strip") ? 2 : -1;
    if (op < 0) zr_stop(name);
    zw_state o = s;
    uint64_t *regs = &o.x0;
    const uint64_t *in = &s.x0;
    int listed[31], count = 0;
    for (int i = 0; i < 31; i++)
        if (s.set & ((zw_u128)1 << (ZW_x0 + i))) listed[count++] = i;
    int with_sp = (s.set & ZW_HAS(sp)) != 0;
    if (count == 1) {
        uint64_t modifier = with_sp ? s.sp : 0;
        if (!zw_a64_pac_checked(key, op, in[listed[0]], modifier, &regs[listed[0]]))
            zr_stop("pointer authentication fails");
    } else if (count == 2 && !with_sp) {
        /* Which register is the pointer is not in the text: both orders are
         * computed, and an authentication fails in at most the order the
         * text does not read. Both failing is a failed check. */
        int first = zw_a64_pac_checked(key, op, in[listed[0]], in[listed[1]], &regs[listed[0]]);
        int second = zw_a64_pac_checked(key, op, in[listed[1]], in[listed[0]], &regs[listed[1]]);
        if (!first && !second) zr_stop("pointer authentication fails");
    } else {
        zr_stop("pointer authentication operands");
    }
    return o;
}
#endif

/* The one AArch64 general register the text gave. */
static uint64_t zw_a64_operand(zw_state s) {
    zw_u128 regs = s.set & ((zw_u128)((1ULL << 31) - 1) << ZW_x0);
    if (!regs || (regs & (regs - 1))) zr_stop("effect operand is not one register");
    const uint64_t *x = &s.x0;
    for (int i = 0; i < 31; i++)
        if (regs == ((zw_u128)1 << (ZW_x0 + i))) return x[i];
    zr_stop("effect operand");
}

/* An effect with one destination register: the text names the destination
 * only where it reads the result (`.rcx`, `.x1`), so every general-register
 * field of the result holds the destination's value. */
static zw_state zw_one_result(zw_state o, uint64_t value) {
    uint64_t *x86 = &o.rax;
    for (int i = 0; i < 16; i++) x86[i] = value;
    uint64_t *a64 = &o.x0;
    for (int i = 0; i < 31; i++) a64[i] = value;
    return o;
}

/* RBIT (IR Aarch64ReverseBits) at 32 and 64 bits of the source register the
 * text gives; a 32-bit result clears the upper half. */
static zw_state zw_a64_reverse_bits(int bits, zw_state s) {
    uint64_t v = zw_a64_operand(s), r = 0;
    if (bits != 32 && bits != 64) zr_stop("reverse bits width");
    for (int i = 0; i < bits; i++)
        if ((v >> i) & 1) r |= 1ULL << (bits - 1 - i);
    return zw_one_result(s, r);
}

/* The x86 bit scans and counts (IR X86BitCount), as the Intel SDM defines
 * them: `x86_bit_count_<op>_bits<N>(src=<source>[, <root>=<prior>])`.
 * The source is `src`, already the N-bit value read (a register narrowed to
 * N bits or a memory read); a 16-bit destination keeps bits 16-63 of its
 * root, whose prior value is the one other register given; a 32-bit one
 * clears bits 32-63. Flags (EFLAGS image): BSF/BSR set ZF for a zero
 * source; POPCNT clears OF, SF, AF, CF and PF and sets ZF for a zero
 * source; LZCNT/TZCNT set CF for a zero source and ZF for a zero count.
 * Flags the SDM leaves undefined are 0. A BSF or BSR of zero leaves its
 * destination undefined, which the text cannot give: it stops. A name
 * without a width, or without `src`, has no input in the text: it stops
 * (the form batch 5 printed, `x86_bit_count_population(rcx=...)`). */
static zw_state zw_x86_bit_count(const char *name, int bits, zw_state s) {
    if ((bits != 16 && bits != 32 && bits != 64) || !(s.set & ZW_HAS(src)))
        zr_stop("x86 bit count: the text gives neither the operand width nor the source");
    const char *op = name + sizeof("x86_bit_count_") - 1;
    uint64_t v = (uint64_t)s.src & (uint64_t)zw_mask(bits), r = 0;
    flags_t f = 0;
    int lead = 0, trail = 0;
    while (lead < bits && !((v >> (bits - 1 - lead)) & 1)) lead++;
    while (trail < bits && !((v >> trail) & 1)) trail++;
    if (zw_starts(op, "forward_scan_") || zw_starts(op, "reverse_scan_")) {
        if (v == 0) zr_stop("x86 bit scan of zero: the destination is undefined");
        r = zw_starts(op, "forward_scan_") ? (uint64_t)trail : (uint64_t)(bits - 1 - lead);
    } else if (zw_starts(op, "population_")) {
        for (int i = 0; i < bits; i++) r += (v >> i) & 1;
        f = (flags_t)(v == 0) << 6;
    } else if (zw_starts(op, "leading_zeros_") || zw_starts(op, "trailing_zeros_")) {
        r = zw_starts(op, "leading_zeros_") ? (uint64_t)lead : (uint64_t)trail;
        f = (flags_t)(v == 0) | (flags_t)(r == 0) << 6;
    } else {
        zr_stop("x86 bit count operation");
    }
    if (zw_starts(op, "forward_scan_") || zw_starts(op, "reverse_scan_")) f = 0;
    if (bits == 16) r = (zw_operand(s, ZW_HAS(src)) & ~(uint64_t)0xffff) | r;
    zw_state o = zw_one_result(s, r);
    o.flags = f;
    return o;
}

#if defined(__x86_64__)
/* x86 SSE floating point (IR X86Float), printed as
 * `x86_float_bits<N>[_integer_bits<M>]_<op>(xmmK=<prior>, mxcsr=<control>,
 * [mxcsr_status=<flags>,] src=<source>)`: N is the width of a lane. The one
 * XMM register given is the register the operation reads: the left operand,
 * and for a scalar operation the lanes the result keeps. `src` holds the
 * source's bits: 128 of them for a packed operation (64 for the conversions
 * of two singles or two doublewords to doubles), else the low lane or the
 * integer. An operation without a left operand (a packed conversion, square
 * root or approximation) names no register. The operation is the whole rest
 * of the name, never a part of it: `packed_add_subtract` is not `add`.
 *
 * The instruction itself runs here under the given MXCSR, so rounding,
 * DAZ/FTZ, the lane order, the operand a minimum or maximum returns, NaNs
 * and the exception flags are the processor's; so are the bits of the
 * reciprocal approximations, which differ between processors. A state with an
 * unmasked exception would fault: it stops. So does a name without its
 * operation: zword prints compare masks, roundings and fused multiply-adds
 * that way when no intrinsic states them. */
typedef double zw_v2d __attribute__((vector_size(16)));
static zw_v2d zw_as_v2d(zw_u128 u) {
    zw_v2d v;
    memcpy(&v, &u, 16);
    return v;
}
static zw_u128 zw_from_v2d(zw_v2d v) {
    zw_u128 u;
    memcpy(&u, &v, 16);
    return u;
}
/* The number after `key` at `*s`, and `*s` past it and its underscore; 0 and
 * `*s` as it was without one. */
static int zw_number_field(const char **s, const char *key) {
    const char *p = *s;
    if (!zw_starts(p, key)) return 0;
    while (*key) key++, p++;
    if (*p < '0' || *p > '9') return 0;
    int v = 0;
    for (; *p >= '0' && *p <= '9'; p++) v = v * 10 + (*p - '0');
    if (*p == '_') p++;
    *s = p;
    return v;
}
static zw_state zw_x86_float(const char *name, zw_state s) {
    const char *op = name + sizeof("x86_float_") - 1;
    int bits = zw_number_field(&op, "bits"), ibits = zw_number_field(&op, "integer_bits");
    int d = bits == 64;
    if (bits != 32 && bits != 64) zr_stop("x86 float: a name without the width");
    if (!*op) zr_stop("x86 float: the name leaves out the operation (a compare mask, a rounding, a fused multiply-add)");
    const zw_u128 *x = &s.xmm0;
    zw_u128 given = s.set & ((zw_u128)0xffff << ZW_xmm0);
    int dst = -1;
    for (int i = 0; i < 16; i++)
        if (given == ((zw_u128)1 << (ZW_xmm0 + i))) dst = i;
    int to_int = zw_is(op, "to_signed") || zw_is(op, "to_signed_truncate");
    int source_only = to_int || zw_is(op, "packed_from_signed") || zw_is(op, "packed_widen") ||
                      zw_is(op, "packed_narrow") || zw_is(op, "packed_to_signed") ||
                      zw_is(op, "packed_to_signed_truncate") || zw_is(op, "packed_square_root") ||
                      zw_is(op, "packed_reciprocal_approx") || zw_is(op, "packed_reciprocal_sqrt_approx");
    if (!(s.set & ZW_HAS(src)) || (source_only ? given != 0 : dst < 0))
        zr_stop("x86 float: the text does not give the operands");
    uint64_t control = (s.set & ZW_HAS(mxcsr)) ? s.mxcsr : mxcsr;
    uint64_t status = (s.set & ZW_HAS(mxcsr_status)) ? s.mxcsr_status : 0;
    if ((control & 0x1f80) != 0x1f80) zr_stop("x86 float with unmasked MXCSR exceptions");
    uint32_t csr = (uint32_t)((control & 0xffc0) | (status & 0x3f)), saved, after;
    uint64_t source = (uint64_t)s.src, integer = 0;
    zw_v2d a = zw_as_v2d(dst >= 0 ? x[dst] : 0);
    zw_v2d b = zw_as_v2d(s.src);
    unsigned char zf = 0, pf = 0, cf = 0;
    int compare = 0, known = 1;
    __asm__ volatile("stmxcsr %0" : "=m"(saved));
    __asm__ volatile("ldmxcsr %0" : : "m"(csr));
#define ZW_SSE(ins) __asm__ volatile(ins " %1, %0" : "+x"(a) : "x"(b))
#define ZW_SSE_OF(when, double_ins, single_ins) \
    else if (when) do { if (d) ZW_SSE(double_ins); else ZW_SSE(single_ins); } while (0)
#define ZW_CMP(ins) __asm__ volatile(ins " %3, %4" : "=@ccz"(zf), "=@ccp"(pf), "=@ccc"(cf) : "x"(b), "x"(a))
#define ZW_TO_INT(ins, type) do { type r_; __asm__ volatile(ins " %1, %0" : "=r"(r_) : "x"(b)); integer = r_; } while (0)
    if (0) {}
    ZW_SSE_OF(zw_is(op, "add"), "addsd", "addss");
    ZW_SSE_OF(zw_is(op, "subtract"), "subsd", "subss");
    ZW_SSE_OF(zw_is(op, "multiply"), "mulsd", "mulss");
    ZW_SSE_OF(zw_is(op, "divide"), "divsd", "divss");
    ZW_SSE_OF(zw_is(op, "minimum"), "minsd", "minss");
    ZW_SSE_OF(zw_is(op, "maximum"), "maxsd", "maxss");
    ZW_SSE_OF(zw_is(op, "square_root"), "sqrtsd", "sqrtss");
    ZW_SSE_OF(zw_is(op, "packed_add"), "addpd", "addps");
    ZW_SSE_OF(zw_is(op, "packed_subtract"), "subpd", "subps");
    ZW_SSE_OF(zw_is(op, "packed_multiply"), "mulpd", "mulps");
    ZW_SSE_OF(zw_is(op, "packed_divide"), "divpd", "divps");
    ZW_SSE_OF(zw_is(op, "packed_minimum"), "minpd", "minps");
    ZW_SSE_OF(zw_is(op, "packed_maximum"), "maxpd", "maxps");
    ZW_SSE_OF(zw_is(op, "packed_square_root"), "sqrtpd", "sqrtps");
    ZW_SSE_OF(zw_is(op, "packed_add_subtract"), "addsubpd", "addsubps");
    ZW_SSE_OF(zw_is(op, "packed_horizontal_add"), "haddpd", "haddps");
    ZW_SSE_OF(zw_is(op, "packed_horizontal_subtract"), "hsubpd", "hsubps");
    ZW_SSE_OF(zw_is(op, "packed_from_signed") && ibits == 32, "cvtdq2pd", "cvtdq2ps");
    ZW_SSE_OF(zw_is(op, "packed_to_signed") && ibits == 32, "cvtpd2dq", "cvtps2dq");
    ZW_SSE_OF(zw_is(op, "packed_to_signed_truncate") && ibits == 32, "cvttpd2dq", "cvttps2dq");
    else if (d && zw_is(op, "widen")) ZW_SSE("cvtss2sd");
    else if (d && zw_is(op, "packed_widen")) ZW_SSE("cvtps2pd");
    else if (!d && zw_is(op, "narrow")) ZW_SSE("cvtsd2ss");
    else if (!d && zw_is(op, "packed_narrow")) ZW_SSE("cvtpd2ps");
    else if (!d && zw_is(op, "reciprocal_approx")) ZW_SSE("rcpss");
    else if (!d && zw_is(op, "reciprocal_sqrt_approx")) ZW_SSE("rsqrtss");
    else if (!d && zw_is(op, "packed_reciprocal_approx")) ZW_SSE("rcpps");
    else if (!d && zw_is(op, "packed_reciprocal_sqrt_approx")) ZW_SSE("rsqrtps");
    else if (zw_is(op, "compare_unordered")) {
        compare = 1;
        if (d) ZW_CMP("ucomisd"); else ZW_CMP("ucomiss");
    } else if (zw_is(op, "compare_ordered")) {
        compare = 1;
        if (d) ZW_CMP("comisd"); else ZW_CMP("comiss");
    } else if (zw_is(op, "from_signed") && ibits == 32) {
        uint32_t v = (uint32_t)source;
        if (d) __asm__ volatile("cvtsi2sdl %1, %0" : "+x"(a) : "r"(v));
        else __asm__ volatile("cvtsi2ssl %1, %0" : "+x"(a) : "r"(v));
    } else if (zw_is(op, "from_signed") && ibits == 64) {
        if (d) __asm__ volatile("cvtsi2sdq %1, %0" : "+x"(a) : "r"(source));
        else __asm__ volatile("cvtsi2ssq %1, %0" : "+x"(a) : "r"(source));
    } else if (zw_is(op, "to_signed") && ibits == 32) {
        if (d) ZW_TO_INT("cvtsd2si", uint32_t); else ZW_TO_INT("cvtss2si", uint32_t);
    } else if (zw_is(op, "to_signed") && ibits == 64) {
        if (d) ZW_TO_INT("cvtsd2si", uint64_t); else ZW_TO_INT("cvtss2si", uint64_t);
    } else if (zw_is(op, "to_signed_truncate") && ibits == 32) {
        if (d) ZW_TO_INT("cvttsd2si", uint32_t); else ZW_TO_INT("cvttss2si", uint32_t);
    } else if (zw_is(op, "to_signed_truncate") && ibits == 64) {
        if (d) ZW_TO_INT("cvttsd2si", uint64_t); else ZW_TO_INT("cvttss2si", uint64_t);
    } else {
        known = 0;
    }
#undef ZW_SSE
#undef ZW_SSE_OF
#undef ZW_CMP
#undef ZW_TO_INT
    __asm__ volatile("stmxcsr %0" : "=m"(after));
    __asm__ volatile("ldmxcsr %0" : : "m"(saved));
    if (!known) zr_stop(name);
    zw_state o = s;
    o.mxcsr_status = after & 0x3f;
    if (compare) {
        /* ZF, PF and CF from the comparison; OF, SF and AF cleared. */
        o.flags = (flags_t)cf | (flags_t)pf << 2 | (flags_t)zf << 6;
    } else if (to_int) {
        o = zw_one_result(o, integer);
    } else {
        zw_u128 r = zw_from_v2d(a);
        zw_u128 *ox = &o.xmm0;
        for (int i = 0; i < 16; i++) ox[i] = r;
    }
    return o;
}
#endif

/* X86WideMultiply and X86Divide at 8 to 64 bits on a register or `src` operand,
 * x86 string stores and moves, the SSE operations above, CPUID and RDTSC on an
 * x86-64 host, AArch64 RBIT and the x86 bit counts above. Everything else
 * stops: its operands are not all in the text. */
static zw_state zw_effect(const char *name, zw_state s) {
    zw_state o = s;
    int bits = zw_bits_of(name);
    if (zw_starts(name, "x86_bit_count_")) return zw_x86_bit_count(name, bits, s);
    if (zw_starts(name, "aarch64_reverse_bits_")) return zw_a64_reverse_bits(bits, s);
    if (zw_starts(name, "x86_wide_multiply_") && (bits == 8 || bits == 16 || bits == 32 || bits == 64)) {
        /* AL * src into AX; AX, EAX or RAX * src into DX:AX, EDX:EAX or
         * RDX:RAX. A 32-bit half clears its register's upper half, an 8- or
         * 16-bit one keeps the rest of the register. */
        /* The 8-bit forms read no DX: there DL may be the operand. */
        zw_u128 implicit = bits == 8 ? ZW_HAS(rax) : ZW_HAS(rax) | ZW_HAS(rdx);
        uint64_t m = zw_operand(s, implicit), lo, hi;
        int wide;
        if (zw_has(name, "signed")) {
            int128_t p = (int128_t)(int64_t)(uint64_t)zw_sign(bits, s.rax) * (int128_t)(int64_t)(uint64_t)zw_sign(bits, m);
            lo = (uint64_t)((zw_u128)p & zw_mask(bits));
            hi = (uint64_t)(((zw_u128)p >> bits) & zw_mask(bits));
            wide = (int128_t)zw_sign(bits, (zw_u128)p) != p;
        } else {
            zw_u128 p = (zw_u128)(s.rax & (uint64_t)zw_mask(bits)) * (m & (uint64_t)zw_mask(bits));
            lo = (uint64_t)(p & zw_mask(bits));
            hi = (uint64_t)((p >> bits) & zw_mask(bits));
            wide = hi != 0;
        }
        /* CF and OF: the high half is significant (MUL: not zero; IMUL:
         * not the sign extension of the low half). SF, ZF, AF and PF are
         * undefined: 0. */
        o.flags = wide ? (flags_t)(1 | (1 << 11)) : 0;
        if (bits == 8) {
            o.rax = (s.rax & ~(uint64_t)0xffff) | (hi << 8) | lo;
        } else if (bits == 16) {
            o.rax = (s.rax & ~(uint64_t)0xffff) | lo;
            o.rdx = (s.rdx & ~(uint64_t)0xffff) | hi;
        } else {
            o.rax = lo;
            o.rdx = hi;
        }
        return o;
    }
    if (zw_starts(name, "x86_divide_") && (bits == 8 || bits == 16 || bits == 32 || bits == 64)) {
        /* AX by an 8-bit divisor into AL (quotient) and AH (remainder);
         * DX:AX, EDX:EAX or RDX:RAX into AX, EAX or RAX and DX, EDX or RDX.
         * A 32-bit result clears its register's upper half, an 8- or 16-bit
         * one keeps the rest of the register. */
        zw_u128 implicit = bits == 8 ? ZW_HAS(rax) : ZW_HAS(rax) | ZW_HAS(rdx);
        uint64_t d = zw_operand(s, implicit) & (uint64_t)zw_mask(bits);
        if (d == 0) zr_stop("divide by zero");
        zw_u128 n = bits == 8 ? (zw_u128)(s.rax & 0xffff)
                              : ((zw_u128)(s.rdx & (uint64_t)zw_mask(bits)) << bits) | (s.rax & (uint64_t)zw_mask(bits));
        uint64_t q, r;
        if (zw_has(name, "signed")) {
            /* Truncating signed division of the 2*bits dividend. */
            int128_t sn = (int128_t)zw_sign(2 * bits, n);
            int128_t sd = (int128_t)zw_sign(bits, d);
            zw_u128 un = sn < 0 ? (zw_u128)0 - (zw_u128)sn : (zw_u128)sn;
            zw_u128 ud = sd < 0 ? (zw_u128)0 - (zw_u128)sd : (zw_u128)sd;
            zw_u128 ur, uq = zw_udivmod(un, ud, &ur);
            int128_t sq = ((sn < 0) != (sd < 0)) ? -(int128_t)uq : (int128_t)uq;
            int128_t sr = sn < 0 ? -(int128_t)ur : (int128_t)ur;
            if ((int128_t)zw_sign(bits, (zw_u128)sq) != sq) zr_stop("divide overflow");
            q = (uint64_t)((zw_u128)sq & zw_mask(bits));
            r = (uint64_t)((zw_u128)sr & zw_mask(bits));
        } else {
            zw_u128 ur, uq = zw_udivmod(n, d, &ur);
            if (uq > zw_mask(bits)) zr_stop("divide overflow");
            q = (uint64_t)uq;
            r = (uint64_t)ur;
        }
        /* Every flag is undefined after a divide: 0. */
        o.flags = 0;
        if (bits == 8) {
            o.rax = (s.rax & ~(uint64_t)0xffff) | (r << 8) | q;
        } else if (bits == 16) {
            o.rax = (s.rax & ~(uint64_t)0xffff) | q;
            o.rdx = (s.rdx & ~(uint64_t)0xffff) | r;
        } else {
            o.rax = q;
            o.rdx = r;
        }
        return o;
    }
#if defined(__x86_64__)
    if (zw_starts(name, "x86_float_")) return zw_x86_float(name, s);
    if (zw_starts(name, "x86_system_cpuid")) {
        /* The host's own answer, as the original instruction gets it. */
        uint32_t a, b, c, d;
        __asm__ volatile("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"((uint32_t)s.rax), "c"((uint32_t)s.rcx));
        o.rax = a, o.rbx = b, o.rcx = c, o.rdx = d;
        return o;
    }
    if (zw_starts(name, "x86_system_rdtsc")) {
        /* The time-stamp counter is machine state: the instruction itself
         * reads it, as the original does (EDX:EAX, upper halves cleared). */
        uint32_t a, d;
        __asm__ volatile("rdtsc" : "=a"(a), "=d"(d));
        o.rax = a, o.rdx = d;
        return o;
    }
#endif
    if (zw_starts(name, "x86_string_") && (zw_has(name, "_store") || zw_has(name, "_move"))) {
        /* Upward with the direction flag clear, downward with it set. */
        uint64_t down = (s.set & ZW_HAS(df)) ? s.df & 1 : df;
        int size = bits / 8;
        int repeat = zw_has(name, "_count");
        uint64_t count = repeat ? s.rcx : 1;
        if (size < 1 || size > 8) zr_stop("string element size");
        for (uint64_t i = 0; i < count; i++) {
            if (zw_has(name, "_store"))
                memcpy((void *)(uintptr_t)o.rdi, &o.rax, (unsigned long)size);
            else {
                memmove((void *)(uintptr_t)o.rdi, (void *)(uintptr_t)o.rsi, (unsigned long)size);
                o.rsi += down ? -(uint64_t)size : (uint64_t)size;
            }
            o.rdi += down ? -(uint64_t)size : (uint64_t)size;
        }
        if (repeat) o.rcx = 0;
        return o;
    }
#if defined(__aarch64__)
    if (zw_starts(name, "aarch64_pointer_auth_")) return zw_a64_pointer_auth(name, s);
#endif
    zr_stop(name);
}

#define zw_unknown(name) (zr_stop("unknown value " name), (uint64_t)0)

/* ------------------------------------------ arm64e pointer authentication */
/* The modifier an arm64e signed pointer from a Mach-O chained fixup is
 * signed with (docs/macho-chained-fixups.md): the 16-bit discriminator
 * alone, or, for an address-diversified slot, blended into bits 48..63 of
 * the slot address, as ptrauth_blend_discriminator() of <ptrauth.h>. */
static inline uint64_t zw_arm64e_blend(uint64_t slot, uint16_t discriminator) {
    return (slot & 0x0000ffffffffffffULL) | ((uint64_t)discriminator << 48);
}

/* ------------------------------------------- copies element by element */
/* A forward `rep movs` whose ranges may overlap: element by element from the
 * lowest address up, each read seeing the writes before it. MSVC and MinGW
 * have these intrinsics. */
#if !defined(_MSC_VER) && !defined(_WIN32)
#define ZW_MOVS(suffix, type)                                                              \
    static inline void __movs##suffix(type *to, const type *from, uint64_t count) {        \
        for (; count != 0; count--, to++, from++) {                                        \
            type element;                                                                  \
            memcpy(&element, from, sizeof element);                                        \
            __asm__ volatile("" : : : "memory");                                           \
            memcpy(to, &element, sizeof element);                                          \
            __asm__ volatile("" : : : "memory");                                           \
        }                                                                                  \
    }
ZW_MOVS(b, uint8_t)
ZW_MOVS(w, uint16_t)
ZW_MOVS(d, uint32_t)
ZW_MOVS(q, uint64_t)
#undef ZW_MOVS
#endif

/* ------------------------------------------- Microsoft atomic intrinsics */
/* The Microsoft x64 intrinsics a PE text prints for x86 locked
 * instructions (_InterlockedExchangeAdd, _InterlockedAnd, _InterlockedOr,
 * _InterlockedXor, _InterlockedExchange, _InterlockedCompareExchange of 8,
 * 16, 32 and 64 bits, and __faststorefence), for a compiler that does not
 * provide them: each is the sequentially consistent GNU builtin and
 * returns the old value. `long` is 32 bits there. */
#if !defined(_MSC_VER) && !defined(_WIN32)
#define ZW_INTERLOCKED(width, type)                                                        \
    static inline type _InterlockedExchangeAdd##width(volatile type *p, type v) {          \
        return __atomic_fetch_add(p, v, __ATOMIC_SEQ_CST);                                 \
    }                                                                                      \
    static inline type _InterlockedAnd##width(volatile type *p, type v) {                  \
        return __atomic_fetch_and(p, v, __ATOMIC_SEQ_CST);                                 \
    }                                                                                      \
    static inline type _InterlockedOr##width(volatile type *p, type v) {                   \
        return __atomic_fetch_or(p, v, __ATOMIC_SEQ_CST);                                  \
    }                                                                                      \
    static inline type _InterlockedXor##width(volatile type *p, type v) {                  \
        return __atomic_fetch_xor(p, v, __ATOMIC_SEQ_CST);                                 \
    }                                                                                      \
    static inline type _InterlockedExchange##width(volatile type *p, type v) {             \
        return __atomic_exchange_n(p, v, __ATOMIC_SEQ_CST);                                \
    }                                                                                      \
    static inline type _InterlockedCompareExchange##width(volatile type *p, type exchange, \
                                                          type comparand) {                \
        return __sync_val_compare_and_swap(p, comparand, exchange);                        \
    }
ZW_INTERLOCKED(8, char)
ZW_INTERLOCKED(16, short)
ZW_INTERLOCKED(, int)
ZW_INTERLOCKED(64, long long)
#undef ZW_INTERLOCKED
static inline void __faststorefence(void) { __atomic_thread_fence(__ATOMIC_SEQ_CST); }
#endif

#endif
