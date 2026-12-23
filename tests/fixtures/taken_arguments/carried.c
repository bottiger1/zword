/* Integers that a call before leaves in their registers. */
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#define EXPORT __declspec(dllexport)
#else
#define NOINLINE __attribute__((noinline))
#define EXPORT __attribute__((visibility("default")))
#endif
typedef unsigned long long u64;

/* The compiler sees that neither touches the second argument's register. */
NOINLINE static u64 leaf(u64 a) { return a * 3 + 1; }
NOINLINE static u64 one(u64 n) { return n * 5 + (n >> 7); }
NOINLINE static u64 two(u64 n, u64 m) { return n * 5 + (m >> 7); }

/* `one` takes one argument; the caller keeps `s` in the third's register
 * over the call, with the second's untouched below it. */
EXPORT u64 calls_one(u64 n) {
    u64 s = leaf(n);
    return one(s) + s;
}
EXPORT u64 calls_one_twice(u64 n) {
    u64 s = leaf(n), t = one(s);
    return one(t) * s + t;
}
/* `m` stays where it came in, over the call of `leaf`. */
EXPORT u64 calls_two(u64 n, u64 m) {
    u64 s = leaf(n);
    return two(s, m) + s;
}
