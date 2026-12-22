/* Three functions of one code over tables that differ past the entries
 * bl_r1 and bl_r2 read, where a build without a symbol table sees the
 * tables end. `edit` makes bl_c0 call bl_f0 where it called bl_f1, and
 * bl_c1 call bl_f1 where it called bl_f2. No table changes. */
#define INNER __attribute__((noinline, noclone)) static
#define API __attribute__((visibility("default")))
#define TABLE static __attribute__((used)) const unsigned char
TABLE bl_t0[16] = {75, 24, 28, 22, 25, 22, 86, 159, 12, 91, 97, 20, 91, 37, 93, 99};
TABLE bl_t1[16] = {75, 24, 28, 22, 25, 22, 86, 88, 12, 91, 97, 20, 91, 121, 93, 99};
TABLE bl_t2[16] = {75, 24, 28, 22, 25, 22, 86, 163, 12, 91, 97, 20, 91, 37, 93, 99};
#define LOOK(t) t[i & 15] * 3 + t[(i >> 4) & 15] + 7
INNER int bl_f0(unsigned i) { return LOOK(bl_t0); }
INNER int bl_f1(unsigned i) { return LOOK(bl_t1); }
INNER int bl_f2(unsigned i) { return LOOK(bl_t2); }
API int bl_r1(void) { return *(const volatile unsigned char *)&bl_t1[5] * 3; }
API int bl_r2(void) { return *(const volatile unsigned char *)&bl_t2[5] * 4; }
#ifdef EDIT
API int bl_c0(unsigned i) { return bl_f0(i) + 1000; }
API int bl_c1(unsigned i) { return bl_f1(i) + 1077; }
#else
API int bl_c0(unsigned i) { return bl_f1(i) + 1000; }
API int bl_c1(unsigned i) { return bl_f2(i) + 1077; }
#endif
