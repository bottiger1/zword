#include "exits.h"

num (*pointer)(num, num);
volatile num seen;

/* `b` is read nowhere. */
extern "C" NOINLINE num returns(num a, num b) { return a * 5; }

extern "C" NOINLINE num switches(num a, num b) {
    switch (a) {
    case 0: return 5;
    case 1: return seen;
    case 2: return seen * 3;
    case 3: return seen ^ 7;
    case 4: return 9;
    case 5: return seen + 77;
    case 6: seen = 4; return 1;
    }
    return 0;
}

extern "C" NOINLINE num traps(num a, num b) {
    if (a == 3) {
#ifdef _MSC_VER
        __debugbreak();
        for (;;) seen = 1;
#else
        __builtin_trap();
#endif
    }
    return seen;
}

extern "C" NOINLINE num jumps_read(num a, num b) { return returns(a + 2, b); }

/* What `outside` gets in the register of `b` is 8. */
extern "C" NOINLINE num sets_other(num a, num b) { return outside(a, 8) + 1; }

/* `b` goes to code that is not in this file. */
extern "C" NOINLINE num jumps_import(num a, num b) { return outside(a, b); }
extern "C" NOINLINE num jumps_pointer(num a, num b) { return pointer(a, b); }
extern "C" NOINLINE num jumps_slot(num a, num b) {
    object *it = (object *)a;
    return it->slots[2](it, b);
}
extern "C" NOINLINE num jumps_read_on(num a, num b) { return jumps_import(a + 2, b); }
extern "C" NOINLINE num calls_import(num a, num b) { return outside(a, b) + 1; }
extern "C" NOINLINE num calls_pointer(num a, num b) { return pointer(a, b) + 1; }

/* The compiler knows that `note` leaves the registers of `a` and `b` alone
 * and may keep them there over the call. */
static NOINLINE void note() { seen = 3; }
extern "C" NOINLINE num calls_twice(num a, num b) {
    note();
    return outside(a, b) + 1;
}
extern "C" NOINLINE num reads_after(num a, num b) {
    note();
    return a ^ b;
}

/* `b` is still in its register there, and nothing takes it. */
extern "C" NOINLINE num jumps_known(num a, num b) { return atoll((const char *)a); }
extern "C" NOINLINE num calls_known(num a, num b) { return atoll((const char *)a) + 1; }

/* `b` goes to the program's own `nan`. */
extern "C" NOINLINE num jumps_own(num a, num b) { return nan((const char *)a + 2, b); }
extern "C" NOINLINE num calls_own(num a, num b) { return nan((const char *)a, b) + 1; }
