/* cond_tail.c: clang, optimising for size, ends ct_one and ct_two in a
   conditional tail call to ct_many, a function of its own that nothing
   else enters. EDIT changes ct_many alone. */
extern int ct_data[64];
int ct_data[64];
#ifdef EDIT
#define V 77
#else
#define V 7
#endif
#define NI __attribute__((noinline, used, minsize))

NI int ct_many(int a) { ct_data[a & 15] -= V; return a - V; }
NI int ct_one(int a) { if (a < 8) return ct_many(a); ct_data[4] = a; return a * 6; }
NI int ct_two(int a) { if (a < 18) return ct_many(a); ct_data[5] = a; return a * 7; }
