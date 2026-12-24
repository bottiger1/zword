// `use` gives `take` the address of v3; built with -DCHANGED it gives it the
// value another call returned, which is the third the text numbers.
#define KEPT extern "C" __attribute__((noinline))

long seen;

KEPT long work(long n) { return n * 5 + seen; }
KEPT long take(long a, long b) { return a * b + seen; }
#ifdef CHANGED
KEPT long other(long n) { return n + seen; }
#define PASSED three
#else
KEPT long v3(long n) { return n + seen; }
#define PASSED (long)v3
#endif

KEPT long use(long n) {
    long one = work(n);
    long two = work(one);
    long three = work(two);
    long four = take(PASSED, three);
    return take(one + two, four) + one * three;
}
