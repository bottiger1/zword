// The low 32 bits of a pointer read as an int: 0xfffffff5 is -11, and
// -11 % 15 is -11, where the pointer 0xfffffff5 gives 5 and one with more
// bits something else. The debug information declares each `whole` a pointer.
#ifdef _MSC_VER
#define X extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define X extern "C" __attribute__((visibility("default"), noinline))
#endif
typedef unsigned long long u64;
#define LOW(p) ((int)(u64)(p))

struct Part { int size, weight; };
int last;
extern int (*taker)(int);
int (*taker)(int);

X int rest_of(void *whole) { return LOW(whole) % 15 + 5; }
X int quotient_of(Part *whole) { return LOW(whole) / 7; }
X int near(const char *whole, int n) { last = n; return LOW(whole) % 9 < 4; }
X int limited(int most, void *whole) {
    int k = LOW(whole);
    if (k < most) last = k / 3;
    return k >> 4;
}
X int of_function(int (*whole)(int)) { return LOW(whole) / 9; }
X int of_table(Part **whole, int n) { return n < 2 ? n : LOW(whole) / (n | 1); }
X int through(Part &whole) { return LOW(&whole) % 15; }
X long long widened(int *whole) { return (long long)LOW(whole) * 3; }
X void kept(void *whole) { last = LOW(whole) / 5; }
X int handed(void *whole, int n) { return taker(LOW(whole) >> n) + 1; }
