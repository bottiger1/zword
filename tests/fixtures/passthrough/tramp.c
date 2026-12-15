/* A trampoline that jumps through a function pointer, called through the
   PLT of a shared object: the PLT slot binds to the trampoline, whose
   destination is not known. p_plt_tramp hands k on untouched in rsi. */
#include <stdint.h>
__attribute__((visibility("hidden"))) int64_t (*volatile fp)(int64_t, int64_t);
__attribute__((noinline, naked)) int64_t tramp(void) { __asm__("jmp *fp(%rip)"); }
__attribute__((noinline)) int64_t p_plt_tramp(int64_t a, int64_t k) {
    int64_t (*t)(int64_t) = (int64_t (*)(int64_t))(void *)tramp;
    return t(a + 1) + 1;
}
