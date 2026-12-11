/* Numbers and addresses in the pair view's pseudocode. Each build pair
 * changes one thing: PAD moves the data, K and K2 change compare constants,
 * KB a 64-bit constant, K4 a constant equal to &wtable. See build.sh. */
#ifdef _MSC_VER
#define KEEP __declspec(noinline) __declspec(dllexport)
#else
#define KEEP __attribute__((noinline, visibility("default")))
#endif
#ifndef PAD
#define PAD 16
#endif
#ifndef K
#define K 0x2000
#endif
#ifndef K2
#define K2 0x2000
#endif
#ifndef KB
#define KB 0x180002000ULL
#endif
volatile unsigned char pad_before[PAD] = {1};
const unsigned char blob[PAD + 0x4000] = {1, 2, 3};
#define table (blob + PAD)
unsigned char wtable[64] = {4, 5};
/* An address the code uses; the data moves with PAD. */
KEEP int f_addr(int n) { return table[n & 0xff] + wtable[n & 7]; }
KEEP const void *f_ptr(void) { return wtable; }
/* Numbers that fall in the mapped range. */
KEEP int f_num(int n) { if (n <= 0x2000) return n * 0x1000; return n & 0x3ff0; }
KEEP unsigned long long f_big(unsigned long long x) { return x == KB ? 1 : x + KB; }
/* A compare constant and a table. */
KEEP int f_both(int n) { if (n == K) return 5; return table[n & 0xff]; }
/* A 64-bit compare constant and a table. */
KEEP int f_both64(unsigned long long x) { if (x == KB) return 5; return table[x & 0xff]; }
/* A constant equal to the address of the table the code also reads. */
#ifndef K4
#define K4 0
#endif
KEEP int f_w(unsigned long long n) { if (n == K4) return 5; return wtable[n & 7]; }
/* A loop bound that equals a mapped address. */
KEEP long f_loop(const int *p) { long s = 0; for (int i = 0; i < K2; i += 0x800) s += p[i >> 11]; return s; }
#ifdef MAIN
int main(int c, char **v) { return f_addr(c) + f_num(c) + (int)f_big(c) + f_both(c) + (int)f_loop((const int *)v) + (f_ptr() != 0); }
#endif
