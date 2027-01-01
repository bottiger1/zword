// A structure of two doubles returned in XMM0 and XMM1. `loop_sum` leaves XMM1
// as it received it; `use_both` reads both parts. `plain_sum` returns a double.
struct Pair { double a, b; };
extern "C" __attribute__((noinline)) Pair loop_sum(double, double b, const double *p, int n) {
    Pair pair = {0, b};
    for (int i = 0; i < n; i++) pair.a += p[i];
    return pair;
}
extern "C" double use_both(const double *p, int n, double k) {
    Pair pair = loop_sum(k, k + 1, p, n);
    return pair.a * pair.b;
}
extern "C" __attribute__((noinline)) double plain_sum(const double *p, int n) {
    double sum = 0;
    for (int i = 0; i < n; i++) sum += p[i];
    return sum;
}
extern "C" double use_plain(const double *p, int n, double k) { return plain_sum(p, n) * 3; }
