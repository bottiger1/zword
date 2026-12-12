/* Fixture: frame objects whose address goes to a callee, is kept,
 * returned, stepped or indexed, for the --readable frame structure
 * (tools/difftest/difftest.py fast --readable). Each reads back bytes a
 * pointer may have written, so a text that spells one byte as two
 * objects computes another value. */
/* t1-raw */
#include "t1corpus.h"

/* 1. A 16-byte store that initialises a structure straddles the address
 *    the callee is given (&s.b): the store starts below the object. */
struct sa_pair { int64_t a, b; };
T1_NOINLINE T1 int64_t sa_read0(int64_t *p) { return p[0]; }
T1 int64_t sa_straddle(int64_t x, int64_t y) {
    struct sa_pair s = { x, y };
    return sa_read0(&s.b) + s.a;
}

/* 2. The caller is decompiled before its callee (fresh store): the callee
 *    writes below its pointer. Defined caller first on purpose. */
T1_NOINLINE T1 int32_t sa_late_clear(int32_t *p);
T1 int32_t sa_caller_first(uint32_t v) {
    int32_t a[4];
    a[1] = (int32_t)v;
    a[2] = 5;
    sa_late_clear(&a[2]);
    return a[1] + a[2];
}
T1_NOINLINE T1 int32_t sa_late_clear(int32_t *p) { p[-1] = 0; return 0; }

/* 3. A callee fills the whole object with a loop (variable index): its own
 *    text shows no constant offset; the caller reads a far member. */
struct sa_big { int64_t first; int64_t mid[6]; int64_t last; };
T1_NOINLINE T1 void sa_fill(int64_t *p, int64_t v) {
    for (int i = 0; i < 8; i++) p[i] = v + i;
}
T1 int64_t sa_far_member(int64_t v) {
    struct sa_big s;
    s.first = 1;
    sa_fill(&s.first, v);
    return s.first + s.last;
}

/* 4. Variable index into a passed array. */
T1_NOINLINE T1 void sa_fill32(int32_t *p) {
    for (int i = 0; i < 8; i++) p[i] = i * 3 + 1;
}
T1 int32_t sa_var_index(uint32_t k) {
    int32_t a[8];
    sa_fill32(a);
    return a[k & 7] + a[0];
}

/* 5. A union written whole, read at narrower widths and offsets. */
union sa_u { uint64_t q; uint32_t d[2]; uint16_t w[4]; uint8_t b[8]; };
T1_NOINLINE T1 void sa_put(union sa_u *u, uint64_t v) { u->q = v; }
T1 uint64_t sa_union(uint64_t v) {
    union sa_u u;
    u.q = 0;
    u.b[1] = 7;
    sa_put(&u, v);
    return (uint64_t)u.d[1] * 3 + u.w[1] * 5 + u.b[3] + u.b[1];
}

/* 6. One array given to two callees at two addresses; one callee writes
 *    below its pointer. */
T1_NOINLINE T1 void sa_prev_store(int32_t *p, int32_t v) { p[-1] = v; }
T1_NOINLINE T1 void sa_store0(int32_t *p, int32_t v) { p[0] = v; }
T1 int32_t sa_two_arrays(int32_t v) {
    int32_t a[4];
    a[0] = 1; a[1] = 2; a[2] = 3; a[3] = 4;
    sa_store0(&a[0], v);
    sa_prev_store(&a[2], v + 1);
    return a[0] + a[1] * 10 + a[2] * 100 + a[3] * 1000;
}

/* 7. One object given to two callees with different extents. */
T1_NOINLINE T1 void sa_touch_lo(int64_t *p) { p[0] = 11; }
T1_NOINLINE T1 void sa_touch_hi(int64_t *p) { p[1] = 22; p[3] = 33; }
T1 int64_t sa_two_extents(int64_t v) {
    int64_t a[4];
    a[0] = v; a[1] = v; a[2] = v; a[3] = v;
    sa_touch_lo(a);
    sa_touch_hi(a);
    return a[0] + a[1] * 3 + a[2] * 5 + a[3] * 7;
}

/* 8. Members of mixed widths in one object passed to a callee that reads
 *    it at another width. */
struct sa_mixed { uint8_t c; uint8_t z; uint16_t s; uint32_t i; uint64_t q; };
T1_NOINLINE T1 uint64_t sa_sum_words(uint32_t *p) { return (uint64_t)p[0] + p[1] + p[2] + p[3]; }
T1 uint64_t sa_mixed_widths(uint64_t v) {
    struct sa_mixed m;
    m.c = (uint8_t)v; m.z = 0; m.s = (uint16_t)(v >> 8); m.i = (uint32_t)(v >> 16); m.q = v * 3;
    return sa_sum_words((uint32_t *)&m) + m.s;
}

/* 9. Pointer returned by the callee walks to a neighbouring object. */
T1_NOINLINE T1 int64_t *sa_identity(int64_t *p) { return p; }
T1 int64_t sa_returned_walk(int64_t v) {
    int64_t a[4] = { 1, 2, 3, 4 };
    int64_t *p = sa_identity(&a[2]);
    p[-1] = v;
    return a[0] + a[1] * 10 + a[2] * 100 + a[3] * 1000;
}

/* 10. No call at all: a constant index from the frame pointer. */
T1 int32_t sa_no_call(uint32_t k) {
    volatile int32_t a[6] = { 1, 2, 3, 4, 5, 6 };
    a[k % 6] = 9;
    return a[0] + a[5] * 10;
}

/* 11. Frame arrays indexed off a pointer into their middle: a variable
 *    index from the frame pointer reaches other elements. */
T1 int32_t sa_neg_index_stack(int32_t k) {
    int32_t a[8] = {1, 2, 3, 4, 5, 6, 7, 8};
    int32_t *p = &a[4];
    p[(k & 7) - 4] = 0;
    return a[0] * 1000 + a[1] * 100 + a[3] * 10 + a[7];
}
T1 int32_t sa_stack_loop(int32_t n, int32_t start) {
    int32_t a[16];
    for (int32_t i = 0; i < 16; i++) a[i] = i * 3;
    int32_t *p = &a[8];
    int32_t m = n & 7;
    for (int32_t i = -m; i < m; i++) p[i] += start & 0xff;
    return a[0] + a[4] + a[8] + a[15];
}
T1 int64_t sa_two_dim(int32_t i, int32_t j) {
    int64_t m[4][5];
    for (int32_t r = 0; r < 4; r++)
        for (int32_t c = 0; c < 5; c++) m[r][c] = r * 10 + c;
    m[i & 3][(j & 7) % 5] = -1;
    return m[0][0] + m[1][2] + m[3][4] + m[i & 3][0];
}
T1 int32_t sa_frame_char_index(int8_t k) {
    char a[16];
    for (int32_t i = 0; i < 16; i++) a[i] = (char)i;
    char *p = &a[8];
    p[k >> 4] = 0;
    return a[0] + a[15];
}

/* 12. Two callees given &a[4] write and read a[0..3]; the caller names only
 *    the address (the bytes below the lowest frame byte it names). */
T1_NOINLINE T1 void sb_fill_around(int32_t *p) {
    for (int i = -4; i < 4; i++) p[i] = i * 7 + 1;
}
T1_NOINLINE T1 int32_t sb_sum_around(int32_t *p) {
    int32_t s = 0;
    for (int i = -4; i < 4; i++) s = s * 3 + p[i];
    return s;
}
T1 int32_t sb_two_callees_below(uint32_t v) {
    int32_t a[8];
    sb_fill_around(&a[4]);
    a[4] = (int32_t)v;
    return sb_sum_around(&a[4]);
}

/* 13. The caller reads below the address it names with a variable index. */
T1 int32_t sb_neg_after_callee(uint32_t k) {
    int32_t a[8];
    int32_t *p = &a[4];
    sb_fill_around(p);
    return p[(int32_t)(k & 7) - 4] + p[0];
}

/* 14. An array reached only through a variable index (and a loop bound
 *    the compiler cannot see). */
T1 int32_t sb_idx_only(uint32_t k, uint32_t n) {
    int32_t a[16];
    int32_t s = 0;
    n = (n & 15) + 1;
    for (uint32_t i = 0; i < n; i++) a[i] = (int32_t)(i * 3 + k);
    for (uint32_t i = 0; i < n; i++) s = s * 5 + a[(i * 7 + k) % n];
    return s;
}

/* 15. A pointer kept in a volatile frame slot, reloaded, and used with
 *    negative constant offsets below the address the text names. */
T1_NOINLINE T1 int32_t sb_nop(int32_t x) { return x + 1; }
T1 int32_t sb_ptr_var(uint32_t v) {
    int32_t a[4];
    int32_t *volatile pp = &a[3];
    int32_t *p = pp;
    p[0] = (int32_t)v; p[-1] = (int32_t)v + 1; p[-2] = (int32_t)v + 2; p[-3] = (int32_t)v + 3;
    int32_t t = sb_nop((int32_t)v);
    return p[-3] * 7 + p[-2] * 5 + p[-1] * 3 + p[0] + t;
}

/* 16. 16-byte aligned vector accesses inside the packed frame. */
#if !defined(_MSC_VER)
typedef float sb_v4 __attribute__((vector_size(16)));
T1_NOINLINE T1 void sb_vtouch(sb_v4 *p) { p[0] = p[0] + p[1]; }
T1 int32_t sb_vec(int32_t x) {
    sb_v4 a[2];
    a[0] = (sb_v4){ (float)x, 1, 2, 3 };
    a[1] = (sb_v4){ 4, 5, 6, (float)x };
    sb_vtouch(a);
    return (int32_t)(a[0][0] + a[0][3] + a[1][3]);
}
#endif

/* 17. Two adjacent objects and a callee that walks from one into the other. */
struct sb_two { int64_t a[2]; int64_t b[2]; };
T1_NOINLINE T1 void sb_walk(int64_t *p, int64_t v) { p[-1] = v; p[-2] = v * 2; }
T1 int64_t sb_adjacent(int64_t v) {
    struct sb_two s = { { 1, 2 }, { 3, 4 } };
    sb_walk(&s.b[0], v);
    return s.a[0] + s.a[1] * 10 + s.b[0] * 100 + s.b[1] * 1000;
}

/* 18. `mov eax, N; call f; sub rsp, rax` where f is no stack probe: the
 *     code allocates f's result (0x40), not N (8). The frame's bottom is
 *     not known, so no frame structure is guessed. */
T1_NOINLINE T1 int64_t sc_below(int64_t *p) { p[-1] = 77; p[-2] = 78; return p[0]; }
T1_NOINLINE T1 int64_t sc_ret64(void) { return 0x40; }
#if !defined(_WIN32)
T1 int64_t sc_fake_probe(int64_t v);
__asm__(
    ".intel_syntax noprefix\n"
    ".text\n"
    ".globl sc_fake_probe\n"
    "sc_fake_probe:\n"
    "    push rbp\n"
    "    mov rbp, rsp\n"
    "    push rbx\n"
    "    sub rsp, 8\n"
    "    mov rbx, rdi\n"
    "    mov eax, 8\n"
    "    call sc_ret64\n"
    "    sub rsp, rax\n"
    "    mov qword ptr [rsp], 5\n"
    "    mov qword ptr [rsp + 0x20], rbx\n"
    "    lea rdi, [rsp + 0x10]\n"
    "    call sc_below\n"
    "    mov rax, qword ptr [rsp]\n"
    "    add rax, qword ptr [rsp + 0x20]\n"
    "    lea rsp, [rbp - 8]\n"
    "    pop rbx\n"
    "    pop rbp\n"
    "    ret\n"
    ".att_syntax\n");
#endif
