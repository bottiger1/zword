/* System V results in two registers (RAX:RDX, XMM0:XMM1) and the
   one-register functions beside them. */
#define EXPORT __attribute__((visibility("default")))
struct ll { long a, b; };
struct dd { double x, y; };
EXPORT struct ll r_ll(long a, long b) { struct ll r = { a + 1, b * 3 }; return r; }
EXPORT struct dd r_dd(double x, double y) { struct dd r = { x + 1.0, y * 3.0 }; return r; }
EXPORT long r_l(long a, double d, double *o) { *o = d * 2.0; return a + 1; }
EXPORT long r_div(long a, long b) { return a / b + a % 7; }
EXPORT double r_d(double x, double y, double *o) { *o = y * 3.0; return x + 1.0; }
