/* Calls through stubs of the image that jump on through a pointer, built
   static without a C library: q_irel is an indirect function, which the
   callers reach through an IPLT entry (an IRELATIVE slot, no symbol), and
   tramp is a trampoline that jumps through a function pointer. Each caller
   hands k on to the destination untouched in rsi. */
#include <stdint.h>
static int64_t q_impl(int64_t a, int64_t k) { return a + k; }
static void *q_resolve(void) { return (void *)q_impl; }
int64_t q_irel(int64_t a, int64_t k) __attribute__((ifunc("q_resolve")));
int64_t (*volatile fp)(int64_t, int64_t);
__attribute__((noinline, naked)) int64_t tramp(void) { __asm__("jmp *fp(%rip)"); }
__attribute__((noinline)) int64_t p_iplt(int64_t a, int64_t k) { return q_irel(a + 1, k) + 1; }
__attribute__((noinline)) int64_t p_tramp(int64_t a, int64_t k) {
    int64_t (*t)(int64_t) = (int64_t (*)(int64_t))(void *)tramp;
    return t(a + 1) + 1;
}
void _start(void) {
    p_iplt(1, 2);
    p_tramp(3, 4);
    for (;;) {
    }
}
