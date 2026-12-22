// Built without debug information: what its parameter points to is known
// from `settle` alone.
#include "given.h"

API int64_t bare(Item *p, int64_t n) { settle(p); return p->parts[2] + n + p->next->kind; }
API void bare_step(Item *p) { while (p->kind) { settle(p); p++; } }
