/* Operations wider than C's type for their operands (see README.md). */
#include <stdint.h>
#include <stdlib.h>
#include <wchar.h>
#if defined(_WIN32)
#define FUNCTION __declspec(dllexport) __declspec(noinline)
#define PARSE _strtoi64
int entry(void) { return 1; }
#else
#define FUNCTION __attribute__((noinline))
#define PARSE strtol
#endif

/* The carry of a 64-bit sum whose left side is a constant on one path. */
FUNCTION uint64_t carry(uint64_t x, const uint32_t *p) {
    uint64_t r;
    if (x & 1) r = x * p[0]; else r = 0xffffffff;
    return r + p[1];
}
/* A signed library result compared as an unsigned number. */
FUNCTION uint64_t below(const char *s, uint64_t base) {
    return ((uint64_t)PARSE(s, 0, 10) <= 4) + base;
}
/* A pointer to elements moved by bytes. */
FUNCTION uint64_t bytes(const wchar_t *s, wchar_t c) {
    return (uint64_t)wcschr(s, c) + 2 * sizeof(wchar_t);
}
