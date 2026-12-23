// GCC keeps a value in an argument register over the call of a function of
// the unit that leaves the register alone (-fipa-ra), and hands it to the
// call after it. And results in XMM0 and XMM1 of which one is a parameter.
#define NI __attribute__((noinline))
int number;
double sum[4];
static NI int plain(int a, int b) { return a * 7 + b / 3; }
static NI int behind(int a, int b) { return plain(a + 1, b) ^ b; }
static NI int looks(int a, double x) { return a * 7 + (x > 3); }
static NI double scaled(int a, double x) { return a * x + 1.5; }
static NI float mixed(int a, double x, float y) { return a * x + y; }
static NI int alone(int a) { return a * 9 + 4; }
static NI int whole(int a, long b, long c) { return a + b * c; }

void after_plain(int a, int b, double *d) { sum[1] = scaled(plain(a, b), d[1]); }
void after_behind(int a, int b, double *d) { sum[1] = scaled(behind(a, b), d[1]); }
void two_kept(int a, int b, double *d) { double x = d[1]; sum[1] = mixed(plain(a, b), x, d[2]); }
void integers_kept(int a, long b, long c) { number = whole(alone(a), b, c); }
// The first call reads it as well.
void read_by_both(int a, double *d) { double x = d[1]; sum[1] = scaled(looks(a, x), x); }
// What this callee reads is not known.
void unknown_callee(int a, double *d, int (*p)(int, double)) { sum[1] = scaled(p(a, d[1]), d[0]); }

struct pair { double low, high; };
struct pair kept_low(double low) { return (struct pair){ low, -0.0 }; }
struct pair kept_first(double a, double b) { return (struct pair){ a, b * 2 }; }
struct pair both_new(double low) { return (struct pair){ low + 1.25, 2.5 }; }
