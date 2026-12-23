// Values a caller keeps in registers its convention does not preserve, over
// calls to functions the compiler knows leave them alone.
#ifdef _MSC_VER
#include <math.h>
#pragma intrinsic(fabs)
#define NOINLINE static __declspec(noinline)
#define EXPORT extern "C" __declspec(dllexport)
#define ABS(x) ((float)fabs(x))
extern "C" void *_AddressOfReturnAddress(void);
#pragma intrinsic(_AddressOfReturnAddress)
#define SLOT() _AddressOfReturnAddress()
extern "C" int _fltused = 0;
#else
#define NOINLINE static __attribute__((noinline))
#define EXPORT extern "C"
#define ABS(x) __builtin_fabsf(x)
#define SLOT() ((void *)((char *)__builtin_dwarf_cfa() - 8))
#endif

struct Unit {
    int level;
    float power, guard, rate;
};

NOINLINE float size_of(float x) { return ABS(x); }
NOINLINE float far_away() { return 1e30f; }
NOINLINE float both(float x, float y) { return size_of(x) + y; }
NOINLINE void clear(Unit *unit) { unit->guard = 0.0f; }
NOINLINE int tally(Unit *unit) { return unit->level * 3; }
NOINLINE void renew(Unit *unit) { unit->guard = 10.0f / unit->power; }

// `v` and `more` stay in XMM registers over the call.
EXPORT float share(Unit *unit, float more) {
    float v = (float)unit->level;
    return v / (size_of(v) + more * 10.0f);
}

// `x` stays over a call that takes nothing.
EXPORT float bounded(Unit *unit, float x) {
    if (x == far_away())
        return unit->power;
    return x * unit->rate;
}

// The callee calls a function itself.
EXPORT float nested(Unit *unit, float x, float y) {
    return both(x, unit->power) * y - x;
}

// The result is made before the call and stays in EAX.
EXPORT int taken(Unit *unit, int count) {
    int left = unit->level * count;
    clear(unit);
    return left;
}

// What `tally` returned is tested after a call that uses XMM0 and leaves EAX.
EXPORT float counted(Unit *unit, float x) {
    int count = tally(unit);
    renew(unit);
    if (count > 0)
        return x;
    return unit->rate;
}

// Where the return address lies, taken after a call that leaves RAX alone.
EXPORT void *slot(Unit *unit) {
    clear(unit);
    return SLOT();
}

// The same on one path, a parameter on the other.
EXPORT void *slot_or(Unit *unit, Unit *other) {
    clear(unit);
    return unit->level ? (void *)other : SLOT();
}

// Returns nothing. Under MSVC the prologue copies RSP to RAX to save
// registers, and RAX still holds that copy at the return.
EXPORT void settle(Unit *unit, float a, float b, float c) {
    float d = a * b, e = b * c, f = a - c, g = a + b, h = c - b;
    float i = d * e, j = d - g, k = e * f;
    clear(unit);
    unit->power = a * d + b * e + c * f + g * h + i * j - k;
    unit->rate = (a + d) * (b + e) * (c + f) * (g + h) * (i + j) * k;
}
