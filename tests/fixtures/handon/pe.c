/* Microsoft x64: each caller hands its second argument on untouched in
   rdx, to a local function directly (c_direct) or through a wrapper whose
   code is one tail call, to a local function (g_loc) or through a pointer
   variable (g_up). */
#include <stdint.h>
#define EXPORT __declspec(dllexport)
__attribute__((noinline)) int64_t F4(int64_t a, int64_t k) { return a * 7 - k; }
int64_t (*volatile up)(int64_t, int64_t);
__attribute__((noinline)) int64_t g_loc(int64_t a, int64_t k) { return F4(a, k); }
__attribute__((noinline)) int64_t g_up(int64_t a, int64_t k) { return up(a, k); }
EXPORT int64_t c_direct(int64_t a, int64_t k) { return F4(a + 1, k) + 1; }
EXPORT int64_t c_set(int64_t a) { return F4(a + 1, a) + 1; }
EXPORT int64_t c_loc(int64_t a, int64_t k) { return g_loc(a + 1, k) + 1; }
EXPORT int64_t c_up(int64_t a, int64_t k) { return g_up(a + 1, k) + 1; }
