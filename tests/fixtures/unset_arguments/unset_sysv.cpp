// As unset.cpp, for System V. See README.md. Never run.
#define EX extern "C" __attribute__((noinline, noclone))
typedef unsigned long long u64;

struct Pool {
    virtual void *take(u64 size);
    virtual int busy();
};
struct Two { u64 first, second; };
extern "C" {
Pool *pool;
void (*hook)();
double level;
u64 kept[8];
}

// One parameter. RDX and the registers behind it reach the jump as they came.
EX void *grab(u64 size) { return pool->take(size); }
EX void twice(u64 size) {
    kept[0] = (u64)grab(size);
    kept[1] = (u64)grab(size + 8);
}
EX void *pass_one(u64 size) {
    kept[2] = 1;
    return grab(size * 2);
}

// A number in XMM0; `tell_twice` leaves the integer registers unset.
EX void tell(double) { hook(); }
EX void tell_twice(u64 size) {
    if (pool->busy()) tell(level);
    kept[2] = size;
}
EX void pass_tell(double value) {
    kept[3] = 1;
    tell(value);
}
EX double measure(u64 at) { return pool->busy() ? level : (double)at; }
EX void tell_measured(u64 at) {
    tell(measure(at));
    kept[4] = at;
}

// Two parameters: `both_twice` leaves the registers behind RSI unset.
EX void *both(u64 size, u64) { return pool->take(size); }
EX void both_twice(u64 size) {
    kept[0] = (u64)both(size, 1);
    kept[1] = (u64)both(size, 2);
}
EX void *pass_both(u64 size, u64 kind) {
    kept[2] = 1;
    return both(size * 2, kind);
}

// The third parameter is the second half of what `halves` returns, in RDX.
EX Two halves(u64 at) { pool->busy(); return {at, at + 1}; }
EX void third(u64, u64, u64) { hook(); }
EX void pass_half() {
    third(kept[3], kept[4], halves(kept[5]).second);
    kept[7] = 1;
}
EX void pass_third(u64 a, u64 b, u64 c) {
    kept[6] = 1;
    third(a, b, c);
}
