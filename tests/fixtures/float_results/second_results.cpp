// Built as second_results.so at -O1, -O2 and -O3 (build.sh). A structure of two
// parts comes back in XMM0 and RAX, or in XMM0 and XMM1.
struct Mean { double sum; long count; };
struct Pair { double a, b; };
struct Quad { float a, b, c, d; };
#define API extern "C" __attribute__((visibility("default")))

// The second part is made for the return alone.
API Mean sum_and_next(const double *p, long n) {
    double s = 0;
    for (long i = 0; i < n; i++) s += p[i];
    return {s, n * 5 + 1};
}
API Pair sum_and_scaled(const double *p, long n, double x) {
    double s = 0;
    for (long i = 0; i < n; i++) s += p[i];
    return {s, x * 3};
}
API Quad scaled(const float *p) { return {p[0] * 2, p[3] * 3, p[5] * 5, p[9] * 7}; }

// It is the number of elements, the divisor too.
API Mean mean(const double *p, long n) {
    double s = 0;
    for (long i = 0; i < n; i++) s += p[i];
    return {s / n, n};
}

// It is the factor, an argument or made here.
API Pair weighed(const double *p, long n, double x, double by) {
    double s = 0;
    for (long i = 0; i < n; i++) s += p[i] * by;
    return {s, by};
}
API Pair halved(const double *p, long n) {
    double s = 0, k = 1;
    for (long i = 0; i < n; i++) { s += p[i] * k; k *= 0.5; }
    return {s, k};
}

// One double.
API double total(const double *p, long n) {
    double s = 0;
    for (long i = 0; i < n; i++) s += p[i];
    return s;
}
