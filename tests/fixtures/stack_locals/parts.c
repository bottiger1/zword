/* Code that is no function of its own, or not shown to be one: the slots
 * above the stack pointer it starts with are the frame of another function,
 * which handed pointers to them on. The callees are other modules'. */
typedef unsigned int u32;
typedef unsigned long long u64;
#ifdef _MSC_VER
#include <excpt.h>
#define EXPORT __declspec(dllexport) __declspec(noinline)
#define LOCAL static __declspec(noinline)
#define COLD
#else
#define EXPORT __attribute__((visibility("default"), noinline))
#define LOCAL static __attribute__((noinline))
#define COLD __attribute__((cold))
#endif

u64 use(void *);
u64 down(const u32 *);
u64 other(u64);
u64 five(u64, u64, u64, u64, u64);
COLD u64 six(u64, u64, u64, u64, u64, u64);

/* MSVC gives the loop a chained unwind record, as only it needs more
 * registers. `use` may keep the pointer, so each `other` may write `pair`. */
EXPORT u64 chained(u64 a, u64 b, u64 c) {
    u64 pair[2];
    u64 i, r = b, s = c, q = a * b;
    if (!b)
        return 0;
    use(pair);
    if (a < 3)
        return b;
    pair[0] = r;
    other(0);
    for (i = 0; i < a; i++) {
        r = r * 3 + other(i) + pair[0];
        s += other(r);
        q ^= other(s + q);
    }
    if (q == 9)
        pair[0] = 1;
    return down((const u32 *)pair) + pair[0] + r + s * q;
}

#ifdef __GNUC__
/* GCC moves the call of a cold function and what goes with it to a part of
 * its own, which runs in this frame. */
EXPORT u64 cold(u64 a, u64 b, u64 c) {
    u64 x = a + 1, r;
    use(&x);
    if (__builtin_expect(a == 3, 0)) {
        x = 5;
        six(a, b, c, a, b, c);
        r = x;
        six(r, a, b, c, a, b);
        __builtin_trap();
    }
    return x + b;
}

/* A function that keeps no frame where it jumps to its cold part: the part's
 * unwind row starts like a function's. */
u64 *kept;
struct words {
    u64 word[3];
};
EXPORT u64 cold_without_frame(u64 a, struct words by_value) {
    kept = &by_value.word[0];
    if (__builtin_expect(a == 3, 0)) {
        by_value.word[1] = 5;
        six(1, 2, 3, 4, 5, 6);
        return by_value.word[0] + by_value.word[1];
    }
    return a + 1;
}
#endif

/* A function other code only jumps to, and one it calls. Each writes a stack
 * argument of its own. */
LOCAL u64 jumped(u64 a, u64 b, u64 c, u64 d, u64 e, u64 f, u64 g, u64 h) {
    *(volatile u64 *)&h = a;
    return other(a + b * 3 + c + d + e + f + g) + *(volatile u64 *)&h;
}
LOCAL u64 called(u64 a, u64 b, u64 c, u64 d, u64 e, u64 f, u64 g, u64 h) {
    *(volatile u64 *)&h = a;
    return other(a + b * 5 + c + d + e + f + g) + *(volatile u64 *)&h;
}
EXPORT u64 jumps(u64 a, u64 b, u64 c, u64 d, u64 e, u64 f, u64 g, u64 h) {
    return jumped(a, b, c, d, e, f, g, h);
}
EXPORT u64 calls(u64 a, u64 b, u64 c, u64 d, u64 e, u64 f, u64 g, u64 h) {
    return called(b, a, d, c, f, e, h, g) + 1;
}

#ifdef _MSC_VER
/* Leaf functions, which have no unwind row: one is called, and one is only
 * taken as an address. */
LOCAL u64 leaf_called(u64 a, u64 b, u64 c, u64 d, u64 e, u64 f) {
    *(volatile u64 *)&f = a;
    return b * 3 + e + *(volatile u64 *)&f;
}
LOCAL u64 leaf_taken(u64 a, u64 b, u64 c, u64 d, u64 e, u64 f) {
    *(volatile u64 *)&f = a;
    return b * 5 + e + *(volatile u64 *)&f;
}
EXPORT u64 calls_leaf(u64 a) {
    use((void *)leaf_taken);
    return leaf_called(a, 0, 0, 0, 7, a + 1) + 1;
}

/* Code the compiler makes of an exception handler. */
EXPORT u64 finally(u64 a) {
    u64 value = a;
    __try {
        use(&value);
    } __finally {
        value += five(a, 2, 3, 4, value);
        use(&value);
    }
    return value;
}
EXPORT u64 filter(u64 a) {
    u64 value = a;
    __try {
        use(&value);
    } __except (use(&value) == a) {
        return 1;
    }
    return value;
}
#endif
