// Functions without unwind data: none of these calls anything or moves the
// stack pointer, so MSVC gives the leaves no row in the exception directory.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
#define ALONE __declspec(noinline)
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#define ALONE __attribute__((noinline))
#endif
inline void *operator new(decltype(sizeof 0), void *at) noexcept { return at; }

struct Reading {
    int value;
    int unit;
    Reading *before;
    ALONE Reading(int value, Reading *before);
    ALONE void clear();
};
ALONE Reading::Reading(int value, Reading *before) : value(value), unit(3), before(before) {}
// Leaves RAX alone.
ALONE void Reading::clear() { value = 0; }

// The debug information says that a constructor returns nothing. MSVC's
// returns `this` all the same, and its callers use that.
EXPORT int placed(void *at, int value) {
    Reading *reading = new (at) Reading(value, nullptr);
    reading->unit += value;
    return reading->unit * 5;
}
// The value stays in RAX over the call: it is no result of `clear`.
EXPORT int taken(Reading *reading) {
    int value = reading->value;
    reading->clear();
    return value;
}
