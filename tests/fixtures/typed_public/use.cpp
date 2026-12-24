// Callers with debug information. Behind each call's own arguments the
// registers hold what the switch before it computed.
#include "lib.h"
#define API extern "C" __declspec(dllexport)
API int calls = 0;

#define PICK(i, k) \
    switch (k) { \
    case 0: i->id = 17; break; \
    case 1: i->id = i->rank * 3; break; \
    case 2: i->rank = 5; break; \
    case 3: i->id ^= 0x55; break; \
    case 4: i->rank -= i->id; break; \
    case 5: i->id = -i->id; break; \
    }

API void use_one(Item *i, unsigned k) { PICK(i, k) one(7); calls += 100; }
API void use_link(Item *i, unsigned k) { PICK(i, k) calls += link(i, i, "ab", i); calls += 101; }
API void use_add(Item *i, unsigned k, Pool *p) { PICK(i, k) p->add(i); calls += 102; }
API void use_count(Item *i, unsigned k, Pool *p) { PICK(i, k) calls += p->count(); calls += 103; }
API void use_trim(Item *i, unsigned k) { PICK(i, k) Pool::trim(8); calls += 104; }
API void use_scale(Item *i, unsigned k) { PICK(i, k) scale(2.5f, 9); calls += 105; }
API void use_mode(Item *i, unsigned k, void (*done)(int)) { PICK(i, k) mode(Fast, done); calls += 106; }
API void use_logged(Item *i, unsigned k) { PICK(i, k) logged("cd"); calls += 107; }
API void use_small(Item *i, unsigned k) { PICK(i, k) calls += small(10).a; calls += 108; }
API void use_large(Item *i, unsigned k) { PICK(i, k) calls += (int)large(11).a; calls += 109; }
API void use_whole(Item *i, unsigned k, Small s) { PICK(i, k) whole(s); calls += 110; }
API void use_copy(Item *i, unsigned k, char *to) { PICK(i, k) copy(to, 12); calls += 111; }
API void use_fast(Item *i, unsigned k) { PICK(i, k) fast(13); calls += 112; }
API void use_same_a(Item *i, unsigned k) { PICK(i, k) same_a(14); calls += 113; }
API void use_sizes(Item *i, unsigned k, Pool *p) { PICK(i, k) calls += (int)p->sizes(15).b; calls += 114; }
API void use_through(Item *i, unsigned k) { PICK(i, k) through(&Pool::count); calls += 115; }
API int use_joined(int a) { Joined j(a); return j.own + j.root; }
API void use_same_b(int a, int b) { same_b(a, b); }
