// Numbers handed to a function of variable arguments. Microsoft's convention
// puts such a double into the integer register of its position as well, by a
// copy of the XMM register: the register is no argument of its own size.
#ifdef _MSC_VER
#define NI static __declspec(noinline)
#define EX extern "C" __declspec(dllexport)
#else
#define NI static __attribute__((noinline, noclone))
#define EX extern "C" __attribute__((visibility("default")))
#endif
#include <emmintrin.h>
#include <stdarg.h>
#ifdef _MSC_VER
extern "C" int _fltused = 0;
#endif

struct Item {
    int id;
    float share;
    double weight;
    double price;
    __m128 color;
};
int g_state;
double g_sum;

NI int tally(const char *format, ...) {
    va_list list;
    va_start(list, format);
    int count = 0;
    for (; *format; format++) {
        if (*format == 'd')
            count = count * 31 + va_arg(list, int);
        else if (*format == 'f')
            g_sum += va_arg(list, double);
        else
            count ^= (int)va_arg(list, long long);
    }
    va_end(list);
    return count + g_state;
}
NI int blend(__m128 a, int k) {
    g_state += k;
    return _mm_movemask_ps(a) + g_state;
}
NI int placed(void *p, int k) {
    g_state ^= k;
    return p ? g_state : 1;
}

EX int either_constant(int k) { return tally("df", k, k > 2 ? 1.0 : 2.0) + 1; }
EX int either_field(Item *i, int k) { return tally("dfd", k, k > 2 ? i->weight : i->price, 7) + 1; }
EX int later_number(Item *i, int k) { return tally("ff", i->share, k > 1 ? (double)i->share : i->weight) + 1; }
EX int changed_sign(Item *i, int k) {
    double x = i->weight;
    if (k > 4) {
        x = -x;
        g_state = 2;
    }
    return tally("fd", x, k) + 1;
}
// Arguments that are integers, or all of a register.
EX int whole_number(Item *i, int k) { return tally("q", k > 2 ? *(long long *)&i->weight : 9) + 1; }
EX int whole_register(Item *i, int k) {
    __m128 v = _mm_loadu_ps((float *)&i->color);
    if (k > 1) v = _mm_add_ps(v, v);
    return blend(v, k) + 1;
}
EX int low_pointer(Item *i, int k) {
    __m128i v = _mm_loadu_si128((__m128i *)&i->color);
    if (k > 1) v = _mm_loadu_si128((__m128i *)i);
    g_state = _mm_cvtsi128_si32(_mm_srli_si128(v, 8));
    return placed((void *)_mm_cvtsi128_si64(v), k) + 1;
}
