// Catch handlers whose last call leaves its result where the body reads it.
// `may`, `pair` and `pair_of_none` may throw, the others do not.
typedef unsigned u32;
typedef unsigned long long u64;
extern "C" u32 may(u32 value);
extern "C" u64 load(u64 value) noexcept;
extern "C" double load_real(u64 value) noexcept;
extern "C" u32 table[64];
struct Pair {
    u64 first, second;
};
extern "C" Pair pair(u64 value);
extern "C" Pair pair_of_none();

// The handler calls `load(b)`, then takes one of two blocks without a call
// back into the body, which adds 1 to `rax`.
extern "C" __attribute__((optimize("O1"))) u64 carried(u64 a, u64 b) {
    bool ok;
    u64 r;
    try {
        may(1);
        ok = true;
    } catch (int) {
        ok = false;
    }
    if (!ok) {
        r = load(b);
        if (a)
            table[0] = 1;
        else
            table[1] = 2;
    } else {
        r = load(a + 7);
    }
    return r + 1;
}

// The same through three branches.
extern "C" __attribute__((optimize("O1"))) u64 carried_far(u64 a, u64 b) {
    bool ok;
    u64 r;
    try {
        may(1);
        ok = true;
    } catch (int) {
        ok = false;
    }
    if (!ok) {
        r = load(b);
        if (a)
            table[0] = 1;
        else
            table[1] = 2;
        if (b)
            table[3] = 1;
        else
            table[4] = 2;
        if (a > b)
            table[5] = 1;
    } else {
        r = load(a + 7);
    }
    return r + 1;
}

// The body has the second half of the result in `rdx`, the handler 5.
extern "C" u64 second(u64 a, u64 b) {
    Pair r;
    try {
        r = pair(a);
    } catch (int) {
        r.first = b;
        r.second = 5;
    }
    return r.first ^ r.second;
}

// The body copies both halves into other registers before the handler comes
// back, which has `b` and 0 there.
extern "C" u64 copied(u64, u64, u64, u64 b) {
    u64 x = 0, y = 0;
    try {
        Pair r = pair_of_none();
        x = r.first;
        y = r.second;
    } catch (...) {
        x = b;
    }
    return x + y;
}

// The result is in `xmm0` on both ways.
extern "C" double floating(u64 a, u64 b) {
    bool ok = true;
    double r;
    try {
        may(1);
    } catch (int) {
        ok = false;
    }
    if (ok)
        r = load_real(a);
    else
        r = load_real(b);
    return r + 1;
}

// The handler has a jump table; its cases write the register of `v`.
extern "C" u64 cases(u64 a, u64 b) {
    u64 v = load(a);
    try {
        may(1);
    } catch (int) {
        switch (b) {
        case 0: v = 1; break;
        case 1: v = load(3); break;
        case 2: v = table[5]; break;
        case 3: v = load(a); break;
        case 4: return 8;
        default: break;
        }
    }
    table[1] = v;
    return v;
}
