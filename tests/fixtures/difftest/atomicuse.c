/* Atomic read-modify-writes whose results feed later code: compare-
   exchange (result, old value, expected written back), fetch-and-op and
   op-and-fetch, the flags of locked add, sub, inc, dec, or, and and xor,
   locked bit tests, 8- to 64-bit operands of either signedness, fences,
   a register exchange, plain read-modify-writes, a locked operation on a
   local, and a compare-exchange loop. Also built by GCC. */
/* t1-gcc */
#include "t1corpus.h"

struct at { uint32_t u; int32_t s; uint64_t q; int64_t sq; uint8_t b; int8_t sb; uint16_t h; int16_t sh; uint32_t exp; uint32_t pad; };

/* CAS: bool result, old value, expected written back on failure */
T1_NOINLINE T1 int64_t c_bool(struct at *p, uint32_t e, uint32_t d) {
    return __atomic_compare_exchange_n(&p->u, &e, d, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST) ? 7 : 9;
}
T1_NOINLINE T1 int64_t c_both(struct at *p, uint32_t e, uint32_t d) {
    _Bool ok = __atomic_compare_exchange_n(&p->u, &e, d, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST);
    return (int64_t)ok * 0x100000000LL + e;            /* e: the old value on failure, unchanged on success */
}
T1_NOINLINE T1 int64_t c_wb(struct at *p, uint32_t d) {   /* expected in memory: written back on failure only */
    _Bool ok = __atomic_compare_exchange_n(&p->u, &p->exp, d, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST);
    return ok + 2 * (int64_t)p->exp;
}
T1_NOINLINE T1 int64_t c_s8(struct at *p, int8_t e, int8_t d) { return __sync_val_compare_and_swap(&p->sb, e, d); }
T1_NOINLINE T1 int64_t c_u16(struct at *p, uint16_t e, uint16_t d) { return __sync_val_compare_and_swap(&p->h, e, d); }
T1_NOINLINE T1 int64_t c_s64ok(struct at *p, int64_t e, int64_t d) { return __sync_bool_compare_and_swap(&p->sq, e, d); }
/* xadd old value vs add-fetch, flags from lock add/sub/inc/dec */
T1_NOINLINE T1 int64_t x_old(struct at *p, uint32_t n) { return __atomic_fetch_add(&p->u, n, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 int64_t x_new(struct at *p, uint32_t n) { return __atomic_add_fetch(&p->u, n, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 int64_t f_deczero(struct at *p) { if (__atomic_sub_fetch(&p->s, 1, __ATOMIC_SEQ_CST) == 0) return 11; return 22; }
T1_NOINLINE T1 int64_t f_decneg(struct at *p) { return __atomic_sub_fetch(&p->s, 1, __ATOMIC_SEQ_CST) < 0 ? 5 : 6; }
T1_NOINLINE T1 int64_t f_incpos(struct at *p) { return __atomic_add_fetch(&p->s, 1, __ATOMIC_SEQ_CST) > 0 ? 5 : 6; }
T1_NOINLINE T1 int64_t f_incle(struct at *p) { return __atomic_add_fetch(&p->sq, 1, __ATOMIC_SEQ_CST) <= 0; }
T1_NOINLINE T1 int64_t f_subz(struct at *p, uint32_t n) { return __atomic_sub_fetch(&p->u, n, __ATOMIC_SEQ_CST) == 0; }
T1_NOINLINE T1 int64_t f_subneg(struct at *p, int32_t n) { return __atomic_sub_fetch(&p->s, n, __ATOMIC_SEQ_CST) < 0; }
T1_NOINLINE T1 int64_t f_addovf(struct at *p, uint32_t n) { uint32_t r = __atomic_add_fetch(&p->u, n, __ATOMIC_SEQ_CST); return r < n; }
T1_NOINLINE T1 int64_t f_add8z(struct at *p, uint8_t n) { return __atomic_add_fetch(&p->b, n, __ATOMIC_SEQ_CST) == 0; }
/* or/and/xor with flags used */
T1_NOINLINE T1 int64_t f_orz(struct at *p, uint32_t m) { return __atomic_or_fetch(&p->u, m, __ATOMIC_SEQ_CST) == 0; }
T1_NOINLINE T1 int64_t f_andnz(struct at *p, uint64_t m) { return __atomic_and_fetch(&p->q, m, __ATOMIC_SEQ_CST) != 0 ? 3 : 4; }
T1_NOINLINE T1 int64_t f_xorneg(struct at *p, int32_t m) { return __atomic_xor_fetch(&p->s, m, __ATOMIC_SEQ_CST) < 0; }
T1_NOINLINE T1 int64_t f_andsle(struct at *p, int16_t m) { return __atomic_and_fetch(&p->sh, m, __ATOMIC_SEQ_CST) <= 0; }
/* bit test-and-set/reset/complement (lock bts/btr/btc) */
T1_NOINLINE T1 int64_t b_set5(struct at *p) { return (__atomic_fetch_or(&p->u, 1u << 5, __ATOMIC_SEQ_CST) & (1u << 5)) != 0; }
T1_NOINLINE T1 int64_t b_reset63(struct at *p) { return (__atomic_fetch_and(&p->q, ~(1ull << 63), __ATOMIC_SEQ_CST) >> 63) & 1; }
T1_NOINLINE T1 int64_t b_comp(struct at *p, uint32_t k) { uint32_t m = 1u << (k & 31); return (__atomic_fetch_xor(&p->u, m, __ATOMIC_SEQ_CST) & m) ? 1 : 0; }
T1_NOINLINE T1 int64_t b_set16(struct at *p) { return (__atomic_fetch_or(&p->h, (uint16_t)0x400, __ATOMIC_SEQ_CST) & 0x400) == 0; }
/* narrow widths and signedness of the old value */
T1_NOINLINE T1 int64_t w_add8(struct at *p, uint8_t n) { return __atomic_fetch_add(&p->b, n, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 int64_t w_adds8(struct at *p, int8_t n) { return __atomic_fetch_add(&p->sb, n, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 int64_t w_add16(struct at *p, uint16_t n) { return __atomic_fetch_add(&p->h, n, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 int64_t w_subs16(struct at *p, int16_t n) { return __atomic_fetch_sub(&p->sh, n, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 int64_t w_xchg8(struct at *p, uint8_t n) { return __atomic_exchange_n(&p->b, n, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 int64_t w_xchgs16(struct at *p, int16_t n) { return __atomic_exchange_n(&p->sh, n, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 int64_t w_sub64(struct at *p, int64_t n) { return __atomic_fetch_sub(&p->sq, n, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 int64_t w_subu8(struct at *p, uint8_t n) { return __atomic_sub_fetch(&p->b, n, __ATOMIC_SEQ_CST); }
/* fences, xchg reg,reg, a non-atomic RMW */
T1_NOINLINE T1 int64_t n_fence(struct at *p) { int64_t a = p->q; __atomic_thread_fence(__ATOMIC_SEQ_CST); return a + p->q; }
T1_NOINLINE T1 int64_t n_mfence(struct at *p) { int64_t a = p->q; __asm__ volatile("mfence" ::: "memory"); return a * 3 + p->q; }
T1_NOINLINE T1 int64_t n_lsfence(struct at *p) { int64_t a = p->q; __asm__ volatile("lfence\n sfence" ::: "memory"); p->q = a + 1; return a; }
T1_NOINLINE T1 int64_t n_lockor(struct at *p) { int64_t a = p->q; __asm__ volatile("lock orq $0, (%%rsp)" ::: "memory"); return a + p->q; }
T1_NOINLINE T1 int64_t n_xrr(int64_t a, int64_t b) { __asm__("xchg %0, %1" : "+r"(a), "+r"(b)); return a * 3 + b; }
T1_NOINLINE T1 int64_t n_plain(struct at *p, uint32_t n) { p->u += n; return p->u; }
T1_NOINLINE T1 int64_t n_lockplain(struct at *p, uint32_t n) { uint32_t r; __asm__ volatile("lock addl %2, %1\n movl %1, %0" : "=r"(r), "+m"(p->u) : "r"(n)); return r; }
/* lock op on a stack slot that is not a fence (a local made atomic) */
T1_NOINLINE T1 int64_t n_local(uint32_t n) { uint32_t v = n; __atomic_fetch_add(&v, 5, __ATOMIC_SEQ_CST); return v; }
/* cas loop updating a 16-bit field (cmpxchg with ax) */
T1_NOINLINE T1 int64_t c_loop16(struct at *p, uint16_t m) {
    uint16_t old = __atomic_load_n(&p->h, __ATOMIC_RELAXED);
    while (!__atomic_compare_exchange_n(&p->h, &old, (uint16_t)(old * m + 1), 0, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) {}
    return old;
}
