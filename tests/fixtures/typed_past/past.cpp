// Calls that hand on more registers than their callee is declared to take,
// where the callee's own code does not show that it leaves them alone: it
// calls through a pointer.
#include <stdint.h>

#define API extern "C" __declspec(dllexport) __declspec(noinline)
extern "C" int _fltused = 0;

struct Item { int64_t id; int64_t rank; };
typedef int64_t (*Next)(Item *);
Next next_step = 0;

API int64_t step(Item *i) { i->rank++; return next_step(i); }

// The registers hold what the switch computed.
#define PICK(i, k) \
    switch (k) { \
    case 0: i->id = 17; break; \
    case 1: i->id = i->rank * 3; break; \
    case 2: i->rank = 5; break; \
    case 3: i->id ^= 0x55; break; \
    case 4: i->rank -= i->id; break; \
    case 5: i->id = -i->id; break; \
    }
API int64_t picked(Item *i, unsigned k) { PICK(i, k) return step(i) + i->id; }

// The caller means the second argument, whatever `step` is declared as.
typedef int64_t (*Two)(Item *, int64_t);
API int64_t forced(Item *i) { return ((Two)step)(i, 5) + 1; }

// The linker folds `mine` with `theirs`, which takes three values.
typedef int64_t (*Three)(Item *, int64_t, int64_t);
extern "C" __declspec(noinline) int64_t mine(Item *i) { i->rank += 9; return next_step(i); }
extern "C" __declspec(noinline) int64_t theirs(Item *i, int64_t b, int64_t c) { i->rank += 9; return ((Three)next_step)(i, b, c); }
API int64_t either(Item *i, int64_t b, int64_t c) { return i->id ? mine(i) + 1 : theirs(i, b, c) + 2; }
API int64_t folded(Item *i, unsigned k) { PICK(i, k) return mine(i) + i->id; }
