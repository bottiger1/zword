// Comparisons that no number of the operand's width can satisfy, or that
// every one does. The limits are held in registers, or come out of a division
// after inlining, so that the compiler compares with them.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
#define register
#define HIDE(limit)
#define NOINLINE __declspec(noinline)
#else
// g++ -O2 does not know the number then.
#define HIDE(limit) __asm__("" : "+r"(limit))
#define NOINLINE __attribute__((noinline, noclone))
#define EXPORT extern "C" __attribute__((visibility("default")))
#endif
typedef unsigned long long u64;
typedef unsigned int u32;
typedef unsigned char u8;

int state;

// `unit` is a constant at every call.
static inline bool too_many(u64 count, u64 unit) {
    return ~0ull / unit < count;
}

// Dead branches: the argument is read in any case.
EXPORT u64 over_64(u64 size) {
    register u64 most = ~0ull;
    if (size > most) state = 11;
    return size + 1;
}
EXPORT u64 divided(u64 count) {
    if (too_many(count, 1)) state = 17;
    return count + 1;
}
EXPORT u64 over_32(u32 size) {
    register u64 most = 0xffffffffu;
    if ((u64)size > most) state = 12;
    return size + 1ull;
}
EXPORT int below_zero(u32 count) {
    register u32 none = 0;
    if (count < none) state = 13;
    return count + 1;
}
EXPORT int every_byte(u8 value) {
    register int most = 255;
    if (value <= most) state = 14;
    else state = 15;
    return value + 1;
}
EXPORT int never_equal(u8 value) {
    register int other = 256;
    if (value == other) state = 16;
    return value + 1;
}
// Ones that some number does satisfy.
EXPORT u64 almost_64(u64 size) {
    register u64 most = ~0ull - 1;
    if (size > most) state = 21;
    return size + 1;
}
EXPORT int below_signed(int count) {
    register int none = 0;
    if (count < none) state = 22;
    return count + 1;
}
EXPORT int sign_extended(signed char value) {
    register u32 most = 255;
    if ((u32)value > most) state = 23;
    return value + 1;
}
// The comparison is the only reader of what `at` points to.
EXPORT int only_reader(const volatile u64 *at) {
    register u64 most = ~0ull;
    if (*at > most) state = 31;
    return 7;
}
EXPORT int only_divided(const volatile u64 *at) {
    if (too_many(*at, 1)) state = 33;
    return 7;
}
EXPORT u64 read_again(const u64 *at) {
    register u64 most = ~0ull;
    if (*at > most) state = 32;
    return *at + 1;
}
// So does a value that no number selects.
EXPORT u64 selected(const volatile u32 *at) {
    register u64 most = 0xffffffffu;
    u32 value = *at;
    return (u64)value > most ? value : 7;
}
EXPORT u64 returned(const volatile u32 *at) {
    register u64 most = 0xffffffffu;
    u32 value = *at;
    if ((u64)value > most) return value;
    return 7;
}
EXPORT u64 quotient(u32 all, u32 parts) {
    register u64 most = 0xffffffffu;
    u32 value = all / parts;
    return (u64)value > most ? value : 7;
}
EXPORT int masked(u32 count, const volatile u32 *at) {
    register u32 none = 0;
    return (count < none) & *at;
}
EXPORT int scaled(u32 count, const volatile u32 *at) {
    register u32 none = 0;
    return (int)(count < none) * (int)*at;
}
// Two comparisons: only one of them can go.
EXPORT u64 one_of_two(const volatile u32 *at, u64 size) {
    register u64 most = 0xffffffffu, all = ~0ull;
    if (size > all) state = 41;
    u32 value = *at;
    return ((u64)value > most ? value : 7) + size;
}
// The value no number selects stays in the register it was loaded into: the
// return and the call find it there, and neither takes it.
EXPORT u32 or_other(const volatile u32 *at, const volatile u32 *other) {
    u64 most = 0xffffffffu;
    HIDE(most);
    u32 value = *at, second = *other;
    return (u64)value > most ? value : second;
}
EXPORT u32 or_quotient(const volatile u32 *at, u32 all, u32 parts) {
    u64 most = 0xffffffffu;
    HIDE(most);
    u32 value = *at;
    return (u64)value > most ? value : all / parts;
}
EXPORT u32 or_next(const volatile u32 *at, const volatile u32 *other) {
    u64 most = 0xffffffffu;
    HIDE(most);
    u32 value = *at, next = *other + 1;
    if ((u64)value > most) next = value;
    return next;
}
EXPORT u32 divided_or(u32 all, u32 parts, const volatile u32 *other) {
    u64 most = 0xffffffffu;
    HIDE(most);
    u32 value = all / parts, second = *other;
    return (u64)value > most ? value : second;
}
EXPORT u32 repeated(const volatile u32 *at, u32 count) {
    u64 most = 0xffffffffu;
    HIDE(most);
    u32 value = *at, last = value;
    for (u32 i = 0; i < count; i++) {
        if ((u64)value > most) last = last * 3 + value;
        state += i;
    }
    return (u64)last > most ? last : state;
}
EXPORT u32 one_each(const volatile u32 *at, const volatile u32 *other, u32 size) {
    u64 most = 0xffffffffu;
    u32 none = 0;
    HIDE(most);
    HIDE(none);
    u32 value = *at, second = *other;
    u32 sum = (u64)value > most ? value : 7;
    return sum + (size < none ? second : 3);
}
NOINLINE int taken(int step) { return state += step; }
EXPORT int left_for_a_call(int step, const volatile u32 *at) {
    u64 most = 0xffffffffu;
    HIDE(most);
    u32 value = *at;
    if ((u64)value > most) return 2;
    return taken(step) + 1;
}
