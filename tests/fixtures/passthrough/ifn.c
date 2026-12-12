/* Calls of a function with no prototype the caller can know (an indirect
   function bound by the dynamic linker) that hand on an integer argument
   untouched: k reaches q_ifn in rsi, and the caller's code never reads it. */
#include <stdint.h>
static int64_t q_ifn_impl(_Bool b, int64_t k) { return b ? k : 22; }
static void *q_ifn_resolve(uint64_t hwcap) { (void)hwcap; return (void *)q_ifn_impl; }
int64_t q_ifn(_Bool b, int64_t k) __attribute__((ifunc("q_ifn_resolve")));
__attribute__((noinline, visibility("default"))) int64_t p_ifn(_Bool b, int64_t k) { return q_ifn(b, k) + 1; }
__attribute__((noinline, visibility("default"))) int64_t p_ifn_cmp(int x, int64_t k) { return q_ifn(x > 5, k) + 1; }
