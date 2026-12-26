// The older value of a variable is what an exception finds: the copy goes on
// in the loop.
typedef long long i64;
#ifdef _MSC_VER
#define EX extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
#else
#define EX extern "C" __attribute__((visibility("default")))
#define NI __attribute__((noinline, noclone, noipa))
#endif
i64 more, busy, seen;
volatile i64 sink;
NI i64 first(i64 k) { return k * 3 + 1 + sink; }
NI i64 check(i64 v) {
    if (v > 900) throw 1;
    sink = v;
    return v + 1;
}
NI void note(i64 a) {
    seen = a;
    more >>= 1;
}
struct Guard {
    i64 v;
    bool on;
    Guard(i64 x) : v(x), on(true) {}
    ~Guard() {
        if (on) note(v);
    }
};

EX i64 guarded(int k) {
    i64 a = first(k), b = a;
    {
        Guard w(a);
        if (!busy) {
            if (k > 3) goto out;
            b = b >> 1;
            goto out;
        }
        while (more) {
            b = b * 3 + 1;
            note(b);
        }
        b = check(b);
    out:
        w.on = false;
    }
    return b;
}

EX i64 caught(int k) {
    i64 a = first(k), b = a;
    try {
        while (more) {
            b = b * 3 + 1;
            note(b);
        }
        b = check(b);
    } catch (int) {
        note(a);
        return a;
    }
    return b;
}
