// Calls through a pointer that is one known function, which a compiler
// leaves as such only without optimization.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#else
#define API extern "C"
#endif
typedef unsigned long long u64;
static u64 fives(u64 x) { return x * 5 + 1; }
static u64 mixed(u64 x) { return x ^ 0x4040; }
static u64 (*const table[3])(u64) = {fives, mixed, fives};
API u64 known(u64 a) { return table[1](a); }
API u64 held(u64 a, int which) {
    u64 (*chosen)(u64) = which ? fives : mixed;
    return chosen(a) + 1;
}
