/* Each caller hands its second argument on untouched in rsi, to a local
   function directly (c_direct) or through a wrapper whose code is one tail
   call: to a local function (g_loc), an import (g_ext), an exported
   function (g_f3, through its PLT entry, or with -fno-plt its GOT slot)
   and a pointer variable (g_up, with -mindirect-branch=thunk through a
   retpoline). */
#include <stdint.h>
int64_t X(int64_t, int64_t);
int64_t F3(int64_t a, int64_t k) { return a - k; }
__attribute__((noinline, visibility("hidden"))) int64_t F4(int64_t a, int64_t k) { return a * 7 - k; }
__attribute__((visibility("hidden"))) int64_t (*volatile up)(int64_t, int64_t);
__attribute__((noinline, visibility("hidden"))) int64_t g_loc(int64_t a, int64_t k) { return F4(a, k); }
__attribute__((noinline, visibility("hidden"))) int64_t g_ext(int64_t a, int64_t k) { return X(a, k); }
__attribute__((noinline, visibility("hidden"))) int64_t g_f3(int64_t a, int64_t k) { return F3(a, k); }
__attribute__((noinline, visibility("hidden"))) int64_t g_up(int64_t a, int64_t k) { return up(a, k); }
int64_t c_direct(int64_t a, int64_t k) { return F4(a + 1, k) + 1; }
int64_t c_set(int64_t a) { return F4(a + 1, a) + 1; }
int64_t c_loc(int64_t a, int64_t k) { return g_loc(a + 1, k) + 1; }
int64_t c_ext(int64_t a, int64_t k) { return g_ext(a + 1, k) + 1; }
int64_t c_f3(int64_t a, int64_t k) { return g_f3(a + 1, k) + 1; }
int64_t c_up(int64_t a, int64_t k) { return g_up(a + 1, k) + 1; }
