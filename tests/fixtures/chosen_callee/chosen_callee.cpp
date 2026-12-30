// Calls through a pointer that one of two known functions is put into, for
// tests/chosen_callee.rs. Each caller passes everything the functions take.
#define NOINLINE __attribute__((noinline))
#define API extern "C" __attribute__((visibility("default")))

struct Counter {
    int n;
    NOINLINE int raise(int k) { n += k; return n; }
    NOINLINE int lower(int k) { n -= k; return -n; }
};
API int chosen_member(Counter *c, int k) {
    int (Counter::*f)(int) = k > 0 ? &Counter::raise : &Counter::lower;
    return (c->*f)(k) + c->n;
}

static NOINLINE int first(int a, int b, int c) { return a * b - c; }
static NOINLINE int second(int a, int b, int c) { return a + b * c; }
API int chosen_three(int a, int b, int c) {
    int (*f)(int, int, int) = a > b ? first : second;
    return f(a, b, c) + 1;
}
// The stores on the way decide what the first argument is.
API int chosen_late(int *p, int a, int b) {
    int (*f)(int, int, int);
    if (a > b) { p[0] = 1; f = first; } else { p[1] = 2; f = second; }
    return f(*p, a, b) + p[2];
}

// Only one of the two uses its second argument.
static NOINLINE int uses(int a, int b) { return a * b; }
static NOINLINE int ignores(int a, int) { return a + 5; }
API int chosen_ignored(int a, int b) {
    int (*f)(int, int) = a > b ? uses : ignores;
    return f(a, b) + 1;
}

// A number the caller received in XMM0 and does not touch.
static NOINLINE double times(double x, int n) { return x * n; }
static NOINLINE double minus(double x, int n) { return x - n; }
API double chosen_number(double x, int n) {
    double (*f)(double, int) = n > 3 ? times : minus;
    return f(x, n) + 1;
}

// The seventh argument is on the stack.
static NOINLINE long sum(long a, long b, long c, long d, long e, long f, long g) { return a + b * c - d + e * f - g; }
static NOINLINE long mix(long a, long b, long c, long d, long e, long f, long g) { return a - b * c + d - e * f + g; }
API long chosen_seven(long a, long b, long c, long d, long e, long f, long g) {
    auto h = a > b ? sum : mix;
    return h(a, b, c, d, e, f, g) + 1;
}

// Nothing is known of the function received: its type is not in the code.
API int chosen_or_given(int (*g)(int, int, int), int a, int b, int c) {
    int (*f)(int, int, int) = a > b ? first : g;
    return f(a, b, c) + 1;
}

// One argument, though registers further on hold what the caller received.
static volatile long total;
static NOINLINE long one(long p) { return total + p; }
static NOINLINE long steps(long p) { for (long i = 0; i < 4; i++) total += i; return p; }
API long chosen_one(long a, long, long c) {
    auto f = a > 3 ? one : steps;
    return f(c + 9) + 1;
}
// Division writes RDX: what is left there is no argument.
static NOINLINE long quotient(long p, long q) { return p / q; }
static NOINLINE long rest(long p, long q) { return p % q; }
API long chosen_division(long, long b, long c) {
    auto f = c > 3 ? quotient : rest;
    return f(c + 9, b) + 1;
}

// A structure passed on the stack.
struct Four { long a[4]; };
static NOINLINE long outer(Four v, long k) { return v.a[0] + v.a[3] * k; }
static NOINLINE long inner(Four v, long k) { return v.a[2] - k; }
API long chosen_structure(Four *p, long k) {
    auto f = k > 0 ? outer : inner;
    return f(*p, k) + 1;
}
