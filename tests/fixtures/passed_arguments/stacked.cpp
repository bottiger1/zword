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
