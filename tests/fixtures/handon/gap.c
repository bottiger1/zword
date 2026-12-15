/* A callee that reads its first and third parameters and not the second:
   the caller hands RSI and RDX on untouched (built as a shared object, so
   the call goes through the PLT entry bound to hG). */
#include <stdint.h>
__attribute__((noinline)) int64_t hG(int64_t a, int64_t b, int64_t c) { return a - c * 5; }
__attribute__((noinline)) int64_t c2(int64_t a, int64_t b, int64_t c) { return hG(a + 1, b, c) + 1; }
