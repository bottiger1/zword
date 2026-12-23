// Pointers that are one of several known functions or objects by the way the
// code came. Built without a symbol table.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define OWN static __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default")))
#define OWN static __attribute__((noinline))
#endif
typedef unsigned long long u64;
OWN u64 fives(u64 x) { return x * 5 + 1; }
OWN u64 mixed(u64 x) { return x ^ 0x4040; }
OWN u64 squared(u64 x) { return x * x + 3; }
static u64 (*const table[3])(u64) = {fives, mixed, squared};
API u64 chosen(u64 a, u64 b, u64 *m) {
    u64 i;
    for (int *p = (int *)m; p != (int *)m + 40; p++)
        *p += (int)a;
    if (b == a * 3)
        i = 1;
    else if (b == 7)
        i = 2;
    else
        i = 0;
    return table[i](i) + m[1];
}

static int left[900], right[900];
API void placed(u64 a, u64 *m) {
    int *p, x;
    if (a == 7) {
        x = (int)m[3];
        p = &left[100];
    } else {
        x = (int)m[5] * 3;
        p = &right[200];
    }
    *p = x;
    // Enough that a compiler has one copy of it, after both ways.
    m[7] = a % 900 * 5 + a / 77;
    m[8] = (a ^ m[9]) * 0x51ed27 + (a >> 7);
    m[10] = m[11] % (a | 1) ^ (m[12] << 3);
}
API int entry(u64 a) { return left[a] + right[a]; }
