// Pointers read by other elements than those their types declare. See README.md.
#include <stdint.h>
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#else
#define NOINLINE __attribute__((noinline))
#endif
#define API extern "C" NOINLINE

enum Tone { TONE_LOW = 1, TONE_MID = 300, TONE_HIGH = 70000 };
struct Slot { int64_t key; int tone; int size; };
struct Row { uint32_t a, b, c, d, e; };

// The element at `n` less the first one; nobody reads `flags`.
#define DIFFERENCE(name, type, element) \
    API uint32_t name(const type *p, uint32_t n, int flags) { \
        const element *q = (const element *)p; \
        return q[n] - q[0]; \
    }
// The same in a structure returned in memory.
#define ROW(name, type, element) \
    API Row name(const type *p, uint32_t n) { \
        const element *q = (const element *)p; \
        Row row = {}; \
        row.b = q[n] - q[0]; \
        return row; \
    }
// The first element written under a condition.
#define MARK(name, type, element) \
    API void name(type *p, uint32_t n, int flags) { \
        if (n & 1) *(element *)p = (element)n; \
    }

DIFFERENCE(tone8, Tone, uint8_t)
DIFFERENCE(tone16, Tone, uint16_t)
DIFFERENCE(wide8, int64_t, uint8_t)
DIFFERENCE(word8, uint32_t, uint8_t)
DIFFERENCE(text8, char *, uint8_t)
DIFFERENCE(real16, double, uint16_t)
DIFFERENCE(slot8, Slot, uint8_t)
ROW(rowtone8, Tone, uint8_t)
ROW(rowwide8, int64_t, uint8_t)
ROW(rowslot16, Slot, uint16_t)
MARK(marktext8, char *, uint8_t)
MARK(markword8, uint32_t, uint8_t)
MARK(markslot16, Slot, uint16_t)
