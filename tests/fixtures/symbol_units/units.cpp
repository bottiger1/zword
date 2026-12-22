// Members, elements and references read through parameters whose types only
// the mangled names state. See README.md.
#include <stdint.h>
#define N __attribute__((noipa))

struct Item { int64_t a, b, c, d, e, f; uint16_t def, other; uint8_t k; };
struct Reg { char *p; int64_t x, y; char *kv; char s[1024]; };
struct Small { short s[8]; };

N void touch(void *p) { *(volatile char *)p = 1; }
N int def_of(const Item *it) { return it->def; }
N int kind_of(const Item *it) { return it->k; }
N int both(const Item *it) { return it->def + it->other * 3; }
N void write(Item *it, long v) { it->a = v; it->def = (uint16_t)v; it->k = 0; }
N char *table(Reg *r) { r->x = 3; touch(r->s); return r->kv; }
N int shorts(const Small *s, int n) { return s->s[n] + s->s[3]; }
N long step(long &r, int n) { return (&r)[n] + (&r)[3]; }
N long same_step(unsigned long *p) { return p[3]; }
N int word(const char *p) { return *(const int *)(p + 8); }
N int letter(const char *p) { return (unsigned char)p[3]; }
N long wide(const unsigned *p) { return *(const long *)(p + 2); }
N int entry(Item **q, int i) { return q[i]->def; }
N int above(int n) { return (unsigned)n > 5 ? 7 : 9; }
N int size_of(const Item &it, int n) { return it.other + n; }
N int given(const Item *it) { return size_of(*it, 3) + 1; }
N int handed(Item &it) { return size_of(it, 4) + it.def; }
