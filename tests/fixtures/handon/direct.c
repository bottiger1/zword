/* A direct call of a local function that reads both its parameters,
   handing the second on untouched in rsi (c_direct), and one that sets
   both (c_set). */
#include <stdint.h>
__attribute__((noinline)) int64_t F5(int64_t a, int64_t k) { return a * 7 - k; }
__attribute__((noinline)) int64_t c_direct(int64_t a, int64_t k) { return F5(a + 1, k) + 1; }
__attribute__((noinline)) int64_t c_set(int64_t a) { return F5(a + 1, a) + 1; }
int main(int c, char **v) { return (int)(c_direct(c, (int64_t)v) + c_set(c)); }
