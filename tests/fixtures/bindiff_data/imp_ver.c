/* imp_ver.c: a library calling and reading what it imports from
   imp_ver_lib.c, which is linked with no version (n), with every symbol in
   version node V1 (imp_ver_v1.map), or with all but i_y in V2
   (imp_ver_v2.map). c_x calls i_x twice and t_x jumps to it; r_x takes its
   address, q_x compares it and s_x stores it; c_w tests and calls the weak
   i_w; g_d reads, g_a takes the address of the variable i_d; g_t reads the
   thread-local i_t. c_y and r_y name i_y alone, and k names nothing. */
typedef int (*fn)(int);
extern int i_x(int);
extern int i_y(int);
extern __attribute__((weak)) int i_w(int);
extern int i_d;
extern __thread int i_t;
#define N __attribute__((noinline))
N int c_x(int x) { return i_x(x) + i_x(x + 1) * 3; }
N int t_x(int x) { return i_x(x * 5 + 2); }
N fn r_x(void) { return i_x; }
N int q_x(fn p) { return p == i_x; }
N void s_x(fn *p) { p[1] = i_x; }
N int c_w(int x) { return i_w ? i_w(x) : 17; }
N int g_d(void) { return i_d * 7; }
N int *g_a(void) { return &i_d; }
N int g_t(int x) { return i_t * 3 + x; }
N int c_y(int x) { return i_y(x) - i_y(x - 1) * 5; }
N fn r_y(void) { return i_y; }
N int k(int x) { return x * 99 + 5; }
