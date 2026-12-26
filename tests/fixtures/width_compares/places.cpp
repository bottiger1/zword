// Where an access stands, once the comparison beside it is answered. Every
// `x > most` below is false for each number `x` can hold. The program makes
// the loads and divisions all the same, each at its place: one that runs on
// every path must not come to stand behind a condition, and one made only to
// test something must not go with the test.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)
#define HIDE(limit)
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline, noclone))
// g++ -O2 does not know the number then.
#define HIDE(limit) __asm__("" : "+r"(limit))
#endif
typedef unsigned long long u64;
typedef unsigned int u32;
typedef const volatile unsigned char byte;
typedef const volatile u32 word;

int state;
NOINLINE int product(int left, int right) { return state += left * right; }
NOINLINE int second_of(int, int second) { return state += second; }

// Loaded or divided first, whatever `k` is: the other reader is behind a
// condition.
EXPORT int one_side(int k, byte *p) {
    int most = 255; HIDE(most);
    int x = *p, r = k;
    if (x > most) r = 9;
    return k > 5 ? x : r;
}
EXPORT int stored_behind(int k, byte *p) {
    int most = 255; HIDE(most);
    int x = *p;
    if (x > most) state = 1;
    if (k > 5) state = x;
    return k;
}
EXPORT int other_side(int k, byte *p) {
    int most = 255; HIDE(most);
    int x = *p, r = k;
    if (k > 5) r = x > most ? 7 : x;
    return r;
}
EXPORT int behind_and(int k, byte *p) {
    int most = 255; HIDE(most);
    int x = *p;
    if (x > most) state = 1;
    return k > 5 && x > 3;
}
EXPORT int late_return(int k, word *p) {
    u64 most = 0xffffffffu; HIDE(most);
    u32 x = *p;
    if (x > most) return x;
    if (k > 5) return x + 1;
    state = 2;
    return k;
}
EXPORT int in_a_loop(int k, word *p) {
    u64 most = 0xffffffffu; HIDE(most);
    u32 x = *p;
    if (x > most) state = 1;
    for (int i = 0; i < k; i++)
        if (i == 7) state = x;
    return k;
}
EXPORT int before_a_store(int k, volatile u32 *p) {
    u64 most = 0xffffffffu; HIDE(most);
    u32 x = *p;
    if (x > most) return x;
    *p = 3;
    if (k > 5) return x + 1;
    state = 2;
    return k;
}
EXPORT int quotient_first(int k, u32 all, u32 parts) {
    u64 most = 0xffffffffu; HIDE(most);
    u32 x = all / parts;
    if (x > most) return x;
    if (k > 5) return x + 1;
    state = 2;
    return k;
}
// The call is handed `x` in a register it does not read.
EXPORT int not_taken(int k, word *p) {
    u64 most = 0xffffffffu; HIDE(most);
    u32 x = *p;
    if (x > most) state = 4;
    second_of(x, k);
    state = 2;
    return k;
}
EXPORT int before_a_call(int k, int n, word *p, word *q) {
    u64 most = 0xffffffffu; HIDE(most);
    u32 x = *p;
    product(k, n);
    u32 y = *q;
    return x > most ? x : y;
}

// The access is made for a test both ways of which do the same.
EXPORT int nothing_either_way(int k, byte *p) {
    int most = 255; HIDE(most);
    int x = *p;
    if (x > 5) k = x > most ? 3 : k;
    return k;
}
EXPORT int second_test(int k, byte *p, byte *q) {
    int most = 255; HIDE(most);
    int x = *p;
    if (k == 1 && *q > 3) {
        if (x > most) state = 3;
    }
    return k;
}
EXPORT int divided_test(int k, int n, byte *p) {
    int most = 255; HIDE(most);
    int x = *p;
    if (k != 5 && k / n < 2) {
        if (x > most) state = 3;
    }
    return k;
}
EXPORT int same_return(int k, int n, byte *p) {
    int most = 255; HIDE(most);
    int x = *p;
    if (k > 1 && k / n >= 2) return x > most ? 9 : 4;
    return 4;
}
EXPORT int each_time(int k, byte *p, byte *q) {
    int most = 255; HIDE(most);
    int i = 0;
    for (; i < k; i++) {
        int x = p[i];
        if (x > 5 && q[i] > 3) {
            if (x > most) state = 1;
        }
    }
    return i;
}
