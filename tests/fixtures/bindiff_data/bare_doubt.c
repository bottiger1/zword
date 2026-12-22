/* Two families of static twins and two banks of counters. `edit` moves
 * bd_inc, bd_s1 and bd_bump from bank A's counters (bd_na, bd_ma) to bank
 * B's (bd_nb, bd_mb), and the callers of bd_r1 and bd_r2, and of bd_s1 and
 * bd_s2, change places. bd_r1 goes on reading bank A, and so does bd_tail,
 * whose code gains a case. So bd_bump counts in a variable bd_tail does
 * not read, though bd_inc and bd_s1 agree that bank A became bank B. */
#define INNER __attribute__((noinline, noclone)) static
#define API __attribute__((visibility("default")))
#define DATA static __attribute__((used))
DATA const unsigned char bd_t3[16] = {131, 24, 28, 22, 25, 22, 86, 163, 12, 91, 97, 20, 91, 38, 93, 99};
DATA const int bd_u1 = 1234567, bd_u2 = 7654321;
DATA int bd_na = 40, bd_ma = 50, bd_pad1[600] = {1, 2, 3};
DATA int bd_nb = 40, bd_mb = 50, bd_pad2[700] = {1, 2, 4};
DATA int bd_nc = 41, bd_pad3[800] = {1, 2, 5};
DATA int bd_nd = 42, bd_pad4[900] = {1, 2, 5};
DATA int bd_ne = 43;
#ifdef EDIT
#define N bd_nb
#define M bd_mb
#define PICK(a, b) b
#else
#define N bd_na
#define M bd_ma
#define PICK(a, b) a
#endif
#define TEXT(t) (const unsigned char *)t
#define READ(v) *(const volatile int *)&v
API int bd_sum(const unsigned char *p, unsigned i) { return p[0] * i + p[1] * 3 + p[2]; }
INNER int bd_r1(unsigned i) { return bd_sum(TEXT("first bank text"), i) + bd_na; }
INNER int bd_r2(unsigned i) { return bd_sum(TEXT("other bank words"), i) + bd_nc; }
INNER int bd_r3(unsigned i) { return bd_sum(bd_t3, i) + bd_nd; }
INNER int bd_s1(int i) { return (READ(bd_u1) ^ i) - N; }
INNER int bd_s2(int i) { return (READ(bd_u2) ^ i) - bd_ne; }
API int bd_k1(unsigned i) { return PICK(bd_r1, bd_r2)(i) + 1000; }
API int bd_k2(unsigned i) { return PICK(bd_r2, bd_r1)(i) * 9; }
API int bd_k3(unsigned i) { return bd_r3(i) - 77; }
API int bd_j1(unsigned i) { return PICK(bd_s1, bd_s2)(i) + 2000; }
API int bd_j2(unsigned i) { return PICK(bd_s2, bd_s1)(i) * 11; }
API int bd_q3(void) { return *(const volatile unsigned char *)&bd_t3[6] * 5; }
API int bd_inc(void) { return N += 3; }
API int bd_bump(void) { return ++M; }
API int bd_same(int k) { return k * 77; }
API int bd_tail(int k) {
#ifdef EDIT
  if (k == 9) return -4;
#endif
  return k * bd_ma;
}
