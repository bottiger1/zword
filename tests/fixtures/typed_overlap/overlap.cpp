// Calls of the one body the run-time library has for `memcpy` and `memmove`.
// See README.md.
typedef unsigned long long size;
extern "C" void *memcpy(void *, const void *, size);
extern "C" void *memmove(void *, const void *, size);
#pragma function(memcpy)

extern "C" __declspec(noinline) void shift_up(char *p, int n) { memmove(p + 1, p, n); *p = 0; }
extern "C" __declspec(noinline) void fill_from(char *p, const char *q, int n) { memcpy(p, q, n); p[n] = 0; }
