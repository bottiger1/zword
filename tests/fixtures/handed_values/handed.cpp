// Catch handlers that go back into the function with other values in the
// registers its body goes on with. `may` may throw, the others do not.
typedef unsigned u32;
typedef unsigned long long u64;
extern "C" u32 may(u32 value);
extern "C" u32 table[64];
extern "C" u64 load(u64 value) noexcept;
extern "C" void drop(u64 value) noexcept;

struct Guard {
    u64 value;
    explicit Guard(u64 value) : value(value) {}
    ~Guard() { drop(value); }
};

// The handler gives `v` a new value; the cleanup of `may(2)` drops it.
extern "C" u64 renewed(u64 a, u64 b) {
    u64 v = load(a);
    try {
        may(1);
    } catch (int) {
        v = load(b);
    }
    {
        Guard guard(v);
        may(2);
    }
    return v;
}

// The same with a second handler that reads the value of the first.
extern "C" u64 twice(u64 a, u64 b) {
    u64 v = load(a);
    try {
        may(1);
    } catch (int) {
        v = load(b);
    }
    try {
        may(2);
        may(3);
    } catch (int) {
        drop(v);
    }
    return v;
}

// A parameter instead of a local variable.
extern "C" u64 parameter(u64 a, u64 b) {
    try {
        may(1);
    } catch (int) {
        a = load(b);
    }
    {
        Guard guard(a);
        may(2);
    }
    return a;
}

// The handler goes back to the top of the loop.
extern "C" u64 again(u64 a, u64 b) {
    u64 v = load(a);
    for (;;) {
        try {
            may(1);
            may((u32)b);
            return v;
        } catch (int) {
            drop(v);
            v = load(v + b);
        }
    }
}

// The handler writes nothing, but the body changes `v` between two calls
// that throw to it: behind it `v` is `load(a)` or `load(b)`.
extern "C" u64 between(u64 a, u64 b) {
    u64 v = load(a);
    try {
        may(1);
        v = load(b);
        may(2);
    } catch (int) {
    }
    drop(v);
    return v;
}

// The code adds 1 to `v` in front of its second call and again in front of
// the last one, which the throw of `may(2)` reaches without the first sum.
// (At -O2 the handler would add instead.)
extern "C" __attribute__((optimize("O1"))) u32 bypassed(u32 v) {
    try {
        may(2);
        table[0] = may(v + 1);
        may(v + 1);
    } catch (int) {
    }
    may(v + 1);
    return v;
}

// The handler leaves every register the body reads as it was.
extern "C" u64 same(u64 a, u64 b) {
    u64 v = load(a);
    try {
        may(1);
    } catch (int) {
        drop(b);
    }
    {
        Guard guard(v);
        may(2);
    }
    return v;
}
