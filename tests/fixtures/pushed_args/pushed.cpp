// Calls whose stack arguments clang pushes, in functions with a cleanup:
// the unwind rows state the pushed bytes (DW_CFA_GNU_args_size), which the
// unwinder pops before it enters the landing pad.
struct Guard {
    long *slot;
    explicit Guard(long *s);
    ~Guard();
};

long counter;

__attribute__((noinline)) Guard::Guard(long *s) : slot(s) { ++*slot; }
__attribute__((noinline)) Guard::~Guard() { --*slot; }

__attribute__((noinline)) long eight(long a, long b, long c, long d, long e, long f, long g,
                                     long h) {
    if (h < 0)
        throw 1;
    return a + b + c + d + e + f + g + h;
}

__attribute__((noinline)) long one(long a) {
    if (a < 0)
        throw 2;
    return a * 3;
}

long pushed(long x) {
    Guard guard(&counter);
    return eight(x, 1, 2, 3, 4, 5, 6, x + 7);
}

long mixed(long x) {
    Guard guard(&counter);
    long a = eight(x, 1, 2, 3, 4, 5, 6, x + 7);
    long b = one(x);
    return a + b;
}

struct Sink {
    virtual long eight(long a, long b, long c, long d, long e, long f, long g, long h) = 0;
};

long virtual_only(Sink *sink, long x) {
    Guard guard(&counter);
    return sink->eight(x, 1, 2, 3, 4, 5, 6, x + 7);
}
