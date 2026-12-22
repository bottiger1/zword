/* imp_exe.c: a program with a fixed base, linked with imp_ver_lib.c. The
   loader copies the variables i_d and i_a into it (COPY), and the address
   of i_x is that of its stub. d_r reads and d_a takes the address of i_d;
   a_m reads the middle of i_a; r_x takes i_x's address and q_x compares it;
   t_x takes the address of a table that holds it, and t_d of one that holds
   addresses in i_d and i_a. */
typedef int (*fn)(int);
extern int i_x(int);
extern int i_d;
extern int i_a[16];
#define N __attribute__((noinline))
static const fn table[2] = {i_x, i_x};
static int *const places[2] = {&i_d, &i_a[4]};
N int d_r(void) { return i_d * 7; }
N int *d_a(void) { return &i_d; }
N int a_m(void) { return i_a[3] * 13; }
N fn r_x(void) { return i_x; }
N int q_x(fn p) { return p == i_x; }
N const fn *t_x(void) { return table; }
N int *const *t_d(void) { return places; }
N int k(int x) { return x * 99 + 5; }
void _start(void) { __builtin_trap(); }
