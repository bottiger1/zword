/* Loads taken before an atomic operation and used behind it: the operation
   may have changed the memory, so the text reads it once, in front. */
typedef unsigned u32;
typedef unsigned long long u64;
#ifdef _MSC_VER
#include <intrin.h>
#define EXPORT __declspec(dllexport) __declspec(noinline)
#define ADD(p, a) (u32)_InterlockedExchangeAdd((volatile long *)(p), (long)(a))
#define SWAP(p, a) (u32)_InterlockedExchange((volatile long *)(p), (long)(a))
#define CAS(p, e, d) (u32)_InterlockedCompareExchange((volatile long *)(p), (long)(d), (long)(e))
int __stdcall DllMain(void *a, unsigned b, void *c) { return 1; }
#else
#define EXPORT __attribute__((noinline))
#define ADD(p, a) __atomic_fetch_add(p, a, __ATOMIC_SEQ_CST)
#define SWAP(p, a) __atomic_exchange_n(p, a, __ATOMIC_SEQ_CST)
#define CAS(p, e, d) __sync_val_compare_and_swap(p, e, d)
#endif
#define ONCE(p) (*(volatile u32 *)(p))

EXPORT u64 step(u32 a, u32 b) { return (u64)a * 3 + b; }

EXPORT u64 sum_stored(u32 *p, int n) {
    u64 r = 0;
    while (n--) {
        u32 a = p[0];
        r = ADD(p, a);
        p[1] = (u32)r + a;
        if ((u32)r == 1)
            r = step(1, 2);
    }
    return r;
}

EXPORT u64 sum_decides(u32 *p) {
    u32 a = ONCE(p);
    u64 r = ADD(p, a);
    if ((u32)r + a == 1)
        r = step(1, 2);
    return r;
}

EXPORT u32 sum_returned(u32 *p) {
    u32 a = ONCE(p);
    return ADD(p, a) + a;
}

EXPORT u32 swap_next(u32 *p) {
    u32 a = ONCE(p);
    return SWAP(p, a + 1) ^ a;
}

EXPORT u32 cas_seen(u32 *p, u32 b) {
    u32 a = ONCE(p);
    return CAS(p, a, b) == a ? 5 : a;
}

EXPORT u32 inc_beside(u32 *p) {
    u32 a = ONCE(p);
    return (ADD(p, 1) ^ a) + 9;
}

/* `q` may be `p`. */
EXPORT u32 other_sum(u32 *p, u32 *q) {
    u32 a = ONCE(q);
    return ADD(p, a) + a;
}

/* GCC reads the plain `*q` a second time itself, behind the operation. */
EXPORT u32 other_plain(u32 *p, u32 *q) {
    u32 a = *q;
    return ADD(p, a) + a;
}

EXPORT u32 other_beside(u32 *p, u32 *q, u32 b) {
    u32 a = *q;
    return SWAP(p, b) + a;
}

/* The source reads the memory again behind the operation. */
EXPORT u32 read_again(u32 *p) {
    u32 a = ONCE(p);
    u32 r = ADD(p, a);
    return r ^ ONCE(p);
}

EXPORT u32 other_again(u32 *p, u32 *q) {
    u32 a = ONCE(q);
    u32 r = ADD(p, a);
    return r ^ ONCE(q);
}
