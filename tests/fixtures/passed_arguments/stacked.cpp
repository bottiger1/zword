// A number passed in memory, which the callee reads as the memory operand of
// a comparison or an addition. Built by build.sh. g++ would change the
// parameters of a function it can see all calls of.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default")))
#define NI __attribute__((noipa))
#endif
typedef unsigned long long u64;
typedef unsigned int u32;

// `f` is the sixth argument of Microsoft x64, the ninth number of System V.
NI static u64 sixth(u32 a, u64 b, u64, u64, double, double f) {
    return f < 3.5 ? a * 3 + b : b + 9;
}
API u64 passes_sixth(u32 a, u64 b, u64 c, u64 d, double e) {
    return sixth(a + 1, b, c, d, 2.0, e) + a;
}
API u64 passes_constants(u32 a, u64 b, u64 c, u64 d) {
    return sixth(a + 1, b, c, d, 2.0, 31.0) + a;
}
NI static double ninth(double a, double, double, double, double, double, double, double, double i) {
    return a * 2 + i;
}
API double passes_ninth(double a, double b) {
    return ninth(a, a, a, a, a, a, a, a, b) + 1;
}

struct Trace {
    float part;
    u32 seen;
    const void *hit;
};
// Five arguments in memory, of 4 and 8 bytes.
NI static bool walks(u32 way, const float *from, const float *to, u64 size, u32 mask,
                     const void *skip, float part, u32 flags, Trace *out) {
    out->part = from[0] * part + to[1];
    out->seen = (way ^ mask) + flags;
    out->hit = size > 8 ? skip : nullptr;
    return out->part > 1.0f;
}
// `at` may be negative as far as the code says: the table is above the
// arguments all the same.
API float passes_beside_table(const float *from, int at, const void *skip) {
    float table[8];
    Trace out;
    for (int i = 0; i < 8; i++)
        table[i] = from[i] * 2.0f;
    if (!walks(3, from, table, 32, 0x202400b, skip, 100.0f, 7, &out))
        return 0;
    return table[at] + out.part;
}
// One of the arguments may be what the store through the index wrote, as far
// as the code says.
API float passes_after_a_store(const float *from, int at, const void *skip) {
    volatile float table[8];
    Trace out;
    for (int i = 0; i < 8; i++)
        table[i] = from[i] * 2.0f;
    table[at] = 3.0f;
    if (!walks(3, from, const_cast<const float *>(table), 32, 0x202400b, skip, 100.0f, 7, &out))
        return 0;
    return table[at] + out.part;
}
