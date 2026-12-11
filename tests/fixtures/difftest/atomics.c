/* x86 atomic read-modify-writes: LOCK XADD, ADD, SUB, AND, OR, XOR,
   CMPXCHG and XCHG of every width, a sequentially consistent fence, and a
   compare-and-swap retry loop. The text prints each as the builtin of the
   image's compiler; the old value is the builtin's result. */
#include "t1corpus.h"


struct counter { uint32_t pad; uint32_t hits; uint64_t total; uint8_t flag; uint16_t mode; };

T1_NOINLINE T1 uint32_t at_add(struct counter *c, uint32_t n) { return __atomic_fetch_add(&c->hits, n, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 void at_inc(struct counter *c) { __atomic_fetch_add(&c->hits, 1, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 uint64_t at_sub64(struct counter *c, uint64_t n) { return __atomic_fetch_sub(&c->total, n, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 void at_or(struct counter *c, uint32_t m) { __atomic_fetch_or(&c->hits, m, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 void at_and16(struct counter *c, uint16_t m) { __atomic_fetch_and(&c->mode, m, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 uint32_t at_xor_new(struct counter *c, uint32_t m) { return __atomic_xor_fetch(&c->hits, m, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 uint64_t at_xchg(struct counter *c, uint64_t v) { return __atomic_exchange_n(&c->total, v, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 void at_store(struct counter *c, uint8_t v) { __atomic_store_n(&c->flag, v, __ATOMIC_SEQ_CST); }
T1_NOINLINE T1 uint32_t at_cas(struct counter *c, uint32_t expected, uint32_t desired) {
    return __sync_val_compare_and_swap(&c->hits, expected, desired);
}
T1_NOINLINE T1 uint32_t at_cas_ok(struct counter *c, uint64_t expected, uint64_t desired) {
    return __atomic_compare_exchange_n(&c->total, &expected, desired, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST);
}
T1_NOINLINE T1 uint32_t at_dec_zero(struct counter *c) { return __atomic_sub_fetch(&c->hits, 1, __ATOMIC_SEQ_CST) == 0; }
T1_NOINLINE T1 uint32_t at_fence(struct counter *c) {
    uint32_t a = c->hits;
    __atomic_thread_fence(__ATOMIC_SEQ_CST);
    return a + c->hits;
}
T1_NOINLINE T1 uint32_t at_cas_loop(struct counter *c, uint32_t m) {
    uint32_t old = __atomic_load_n(&c->hits, __ATOMIC_RELAXED);
    while (!__atomic_compare_exchange_n(&c->hits, &old, old * m + 1, 0, __ATOMIC_SEQ_CST, __ATOMIC_RELAXED)) {
    }
    return old;
}
