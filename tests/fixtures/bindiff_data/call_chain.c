/* Three functions of one code over three tables, each with a caller of one
 * code. The tables differ past the element middle_1() to middle_3() read.
 * EDIT: each of first(), second() and third() calls the next one's function;
 * no table changes. */
#ifdef _MSC_VER
#define INNER __declspec(noinline) static
#define API __declspec(dllexport)
#define TABLE static const unsigned char
#else
#define INNER __attribute__((noinline, noclone)) static
#define API __attribute__((visibility("default")))
#define TABLE static __attribute__((used)) const unsigned char
#endif
TABLE one[16] = {75, 24, 28, 22, 25, 22, 86, 88, 12, 91, 97, 20, 91, 121, 93, 99};
TABLE two[16] = {75, 24, 28, 22, 25, 22, 86, 163, 12, 91, 97, 20, 91, 37, 93, 99};
TABLE three[16] = {75, 24, 28, 22, 25, 29, 86, 163, 12, 91, 97, 20, 91, 37, 93, 99};
#define SUM(table) table[at & 15] * 3 + table[(at >> 4) & 15] + 7
INNER int sum_1(unsigned at) { return SUM(one); }
INNER int sum_2(unsigned at) { return SUM(two); }
INNER int sum_3(unsigned at) { return SUM(three); }
INNER int mix_1(unsigned at) { return sum_1(at * 5) ^ 0x55; }
INNER int mix_2(unsigned at) { return sum_2(at * 5) ^ 0x55; }
INNER int mix_3(unsigned at) { return sum_3(at * 5) ^ 0x55; }
#define READ(table) *(const volatile unsigned char *)&table[6]
API int middle_1(void) { return READ(one) * 3; }
API int middle_2(void) { return READ(two) * 4; }
API int middle_3(void) { return READ(three) * 5; }
#ifdef EDIT
API int first(unsigned at) { return mix_2(at) + 1000; }
API int second(unsigned at) { return mix_3(at) + 1077; }
API int third(unsigned at) { return mix_1(at) * 9; }
#else
API int first(unsigned at) { return mix_1(at) + 1000; }
API int second(unsigned at) { return mix_2(at) + 1077; }
API int third(unsigned at) { return mix_3(at) * 9; }
#endif
