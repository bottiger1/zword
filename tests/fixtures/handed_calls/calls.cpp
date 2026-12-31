// Catch handlers whose last call is one of the image's own functions, or one
// that leaves a second result. `may` and `pair` may throw, the others do not.
typedef unsigned u32;
typedef unsigned long long u64;
struct Pair {
    u64 first, second;
};
struct Reals {
    double first, second;
};
extern "C" u32 may(u32 value);
extern "C" Pair pair(u64 value);
extern "C" Pair pair_of(u64 value) noexcept;
extern "C" Reals reals_of(u64 value) noexcept;
extern "C" u64 counter;

static __attribute__((noinline)) void count() noexcept { counter++; }
static __attribute__((noinline)) void set(u64 value) noexcept { counter = value * 3; }

// `count` and `set` write `rax` only, so g++ keeps `second` in `rcx` across
// both calls (`-fipa-ra`), in the body and in the handler.
extern "C" u64 kept(u64 a, u64 b) {
    u64 first, second;
    bool ok = true;
    try {
        may(1);
    } catch (int) {
        ok = false;
    }
    if (ok) {
        first = counter + a;
        second = counter ^ b;
        count();
    } else {
        first = counter * b;
        second = counter - 3;
        set(b);
    }
    return first * 5 + second;
}

// Both halves of a result where the call left them, on both ways.
extern "C" u64 halves(u64 a, u64 b) {
    Pair r;
    bool ok = true;
    try {
        may(1);
    } catch (int) {
        ok = false;
    }
    if (ok)
        r = pair_of(a);
    else
        r = pair_of(b);
    return r.second * 3 + r.first;
}

// The second half, moved to another register before the handler's last call.
extern "C" u64 moved(u64 a, u64 b) {
    u64 x;
    try {
        x = pair(a).second;
        may(3);
    } catch (int) {
        x = pair_of(b).second;
    }
    return x;
}

// The second half of a floating-point result, in `xmm1`.
extern "C" double real_halves(u64 a, u64 b) {
    Reals r;
    bool ok = true;
    try {
        may(1);
    } catch (int) {
        ok = false;
    }
    if (ok)
        r = reals_of(a);
    else
        r = reals_of(b);
    return r.second * 3 + r.first;
}
