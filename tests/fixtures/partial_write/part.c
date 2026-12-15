/* Partial-register writes before an atomic: clang -O2 for x86-64 Windows
   writes `mov ax, 0xffff` before `lock xadd [rcx], ax` in i_dec16 and then
   reads only AX, so no bit of the caller's RAX reaches the result. x_16
   reads its second parameter (RDX) whole. */
#include <stdint.h>
struct au {
    int16_t sh;
    int8_t sb;
    uint16_t h;
};
#define EXPORT __declspec(dllexport) __attribute__((noinline))
EXPORT int64_t i_dec16(struct au *p) { return __atomic_sub_fetch(&p->sh, 1, __ATOMIC_SEQ_CST); }
EXPORT int64_t i_inc8(struct au *p) { return __atomic_add_fetch(&p->sb, 1, __ATOMIC_SEQ_CST); }
EXPORT int64_t x_16(struct au *p, uint16_t m) {
    return __atomic_exchange_n(&p->h, m, __ATOMIC_SEQ_CST) + (int64_t)p->h * 2;
}
