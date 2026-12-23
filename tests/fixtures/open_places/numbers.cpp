// Numbers passed to a variadic function (AL counts the XMM registers) and to
// a function that ignores them.
#include <stdarg.h>
#define NI __attribute__((noinline))
#define EX extern "C" NI
typedef unsigned char u8;
typedef unsigned long u64;
volatile int st[256];
volatile double sd[8];
namespace ns {
NI void va(const char *f, ...) {
    va_list ap;
    va_start(ap, f);
    sd[1] = va_arg(ap, double);
    st[4] = va_arg(ap, int);
    va_end(ap);
}
}
// The parameter `d` stays in XMM0.
EX void hands_on(const char *f, double d) { ns::va(f, d); }
EX void hands_on_first(const char *f, double d) { ns::va(f, d, 3); st[1] = 2; }
EX void no_number(const char *f) { ns::va(f, 3); st[1] = 2; }
EX void one_number(const char *f) { ns::va(f, 2.5, 3); st[1] = 2; }

NI int small(short a, bool b, float c) { return st[a & 7] + b; }
// Reads none of the three numbers and does not touch XMM2.
template <class... Y> NI int ignores(bool a, u8 b, u8 c, int d, Y... x) {
    int s = 0;
    if (st[8]) s ^= (int)b;
    for (int i = 0; i < st[7]; i++) s += small((short)275, a, (float)(d + 325));
    if (st[11]) s ^= (int)a;
    return s;
}
EX int three_loaded(u64 p, int q) {
    int s = ignores(true, (u8)(p + 162), (u8)(p + 789), q, 10.0, 53.0, 47.0);
    st[8] = 5;
    return s;
}
