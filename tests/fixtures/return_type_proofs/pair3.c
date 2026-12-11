/* System V two-register results whose text must give both registers right,
   and registers cleared before a return that prove no result: a 128-bit
   product whose low half both registers read, three floats with two packed
   in XMM0, a structure stored member by member and loaded whole at -O0,
   the high half of a product (cleared RDX at -O0), and with
   -fzero-call-used-regs every register the function used cleared, which
   for a pair with a zero member is the same code as for a scalar. */
#define EXPORT __attribute__((visibility("default"), noinline))
struct fff { float a, b, c; };
struct il { int a; int b; long c; };
struct ll { long a, b; };
struct ffl { float a, b; long c; };
EXPORT __int128 r_i128(long a, long b) { return (__int128)a * b + 1; }
EXPORT struct fff r_fff(float a) { struct fff r = { a, a * 2, a * 3 }; return r; }
EXPORT struct il r_il(int a, long c) { struct il r = { a, a + 1, c }; return r; }
EXPORT unsigned long pr_mulhi(unsigned long a, unsigned long b) {
    return (unsigned long)(((unsigned __int128)a * b) >> 64);
}
EXPORT void v_copy(int *p, const int *q) { *p = *q; }
EXPORT void v_store(long *p, long v) { p[0] = v * 3; p[1] = v * 3 + 1; }
EXPORT long s_div(long a, long b) { return b ? a / b : 0; }
EXPORT struct ll z_hi(long a) { struct ll r = { a * 3, 0 }; return r; }
EXPORT unsigned __int128 z_widen(unsigned long a) { return a; }
EXPORT struct ffl x_ffl(float a, long c) { struct ffl r = { a, a * 4, c + 1 }; return r; }
