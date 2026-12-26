// Functions whose last call leaves a result in RAX and keeps XMM0, which
// holds a double from before it: the code does not say which one is returned.
#define API extern "C" __declspec(dllexport)
#define NI static __declspec(noinline)

extern "C" int _fltused = 0;
volatile int seen;

NI int weigh(const int *a, int n, int k, double w, short last) {
    if (seen > 90) return last ? 3 : 4;
    return (a[2] + n * 4 + k * 5 + (int)(w * 2.0) + last * 7) ^ seen;
}
NI int sum(int *a, int n, int k, int room) {
    seen = n ? 3 : 5;
    return (a[1] + n * 4 + k * 5 + room * 7) ^ seen;
}

// Returns the integer of `sum`. The double is of the loop's calls only.
API int sum_after_weights(const int *from, float x, int k) {
    int table[8];
    for (int i = 0; i < 8; i++) table[i] = from[i] + k;
    int r = 0;
    for (int i = 0; i < 3; i++) {
        r ^= weigh(table, seen, k, (double)x, (short)table[i & 7]);
        table[(i + k) & 7] = r;
    }
    return sum(table, from[7], k, from[1]);
}

// Returns the double, which it also used.
API double weight_before_sum(const int *from, float x, int k) {
    int table[8];
    for (int i = 0; i < 8; i++) table[i] = from[i] + k;
    double w = (double)x;
    int r = 0;
    for (int i = 0; i < 3; i++) {
        r ^= weigh(table, seen, k, w, (short)table[i & 7]);
        table[(i + k) & 7] = r;
    }
    sum(table, from[7], k, from[1]);
    return w;
}
