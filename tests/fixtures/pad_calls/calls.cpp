// Arms that make the same call, whose exceptions run different cleanups or
// the same one.
extern "C" int may(int value);
extern "C" void drop(int value);
extern "C" int total;

struct Guard {
    int value;
    bool on;
    explicit Guard(int value) : value(value), on(true) {}
    ~Guard() {
        if (on)
            drop(value);
    }
    void done() { on = false; }
};

// `drop(1)` runs when the first call throws, `drop(2)` when the second does.
extern "C" int two_cleanups(int a, int b) {
    int result = 0;
    if (a == 0) {
        Guard guard(1);
        result = may(b);
        guard.done();
    } else if (b != 7) {
        Guard guard(2);
        result = may(b);
        guard.done();
    } else {
        total += 5;
    }
    return result + total;
}

// Only the first call has a cleanup.
extern "C" int one_cleanup(int a, int b) {
    int result = 0;
    if (a == 0) {
        Guard guard(1);
        result = may(b);
        guard.done();
    } else if (b != 7) {
        result = may(b);
    } else {
        total += 5;
    }
    return result + total;
}

// One object is alive at both calls, so one cleanup runs whichever throws.
// (g++ would join the calls itself.)
extern "C" __attribute__((optimize("no-crossjumping"))) int same_cleanup(int a, int b) {
    Guard guard(1);
    if (a == 0)
        may(b);
    else if (b != 7)
        may(b);
    else
        total += 5;
    guard.done();
    return total;
}
