/* Three builds of one library: A (LEVEL 0) by one compiler's settings, B
   (LEVEL 1) and C (LEVEL 2) by another's. A change made at level 1 is in
   both B and C; one made at level 2 is in C alone. */
struct s { long a, b, c; };
extern int say(const char *, long);
extern int first(long), second(long), third(long);
#if LEVEL == 2
extern int fresh_import(long);
#endif
#define F __attribute__((noinline))

int tab[4] = {1, 2, 3, LEVEL == 2 ? 9 : 4};

/* The change is in B already. */
F int t_there(struct s *p) {
#if LEVEL >= 1
    if (p->a == 77)
        return say("early", p->b);
#endif
    return first(p->b) + second(p->c);
}
/* The change is in C alone. */
F int t_new(struct s *p) {
#if LEVEL >= 2
    if (p->a == 77)
        return say("early", p->b);
#endif
    return first(p->b) + second(p->c);
}
/* One change is in B, another in C alone. */
F int t_partly(struct s *p) {
#if LEVEL >= 1
    if (p->a == 77)
        return say("early", p->b);
#endif
#if LEVEL >= 2
    third(p->b);
#endif
    return first(p->b) + second(p->c);
}
/* As t_there; in C alone a limit moves by one. */
F int t_limit(struct s *p) {
#if LEVEL >= 1
    if (p->a == 77)
        return say("early", p->b);
#endif
    if (p->c < (LEVEL >= 2 ? 41 : 40))
        return first(p->b);
    return second(p->c);
}
/* As t_there; in C alone the two sides of a test change places. */
F int t_sides(struct s *p) {
#if LEVEL >= 1
    if (p->a == 77)
        return say("early", p->b);
#endif
    if ((p->c < 40) == (LEVEL < 2))
        return first(p->b);
    return second(p->b);
}
/* As t_there; in C alone another member is passed on. */
F int t_member(struct s *p) {
#if LEVEL >= 1
    if (p->a == 77)
        return say("early", p->b);
#endif
    return first(LEVEL >= 2 ? p->c : p->b) + second(p->c);
}
/* As t_there; in C alone a sum is a product. */
F int t_product(struct s *p) {
#if LEVEL >= 1
    if (p->a == 77)
        return say("early", p->b);
#endif
    return first(LEVEL >= 2 ? p->b * p->c : p->b + p->c);
}
/* As t_there; in C alone the table that is read holds another number. */
F int t_table(struct s *p) {
#if LEVEL >= 1
    if (p->a == 77)
        return say("early", p->b);
#endif
    return first(p->b) + tab[p->c & 3];
}
/* As t_there; in C alone the text is another. */
F int t_text(struct s *p) {
#if LEVEL >= 1
    if (p->a == 77)
        return say(LEVEL >= 2 ? "late" : "early", p->b);
#endif
    return first(p->b) + second(p->c);
}
/* In C alone the arguments of a function change places. */
F int t_args(struct s *p, long x, long y) {
#if LEVEL >= 2
    return say("args", y - x);
#else
    return say("args", x - y);
#endif
}

/* A function that is gone from B, and one that is new in C and stands in
   its place: called from there and of the same form, but another function. */
#if LEVEL < 2
F static int gone_one(long x) {
    if (x > 5) return first(x + 3) * 7;
    return second(x);
}
int caller(long x) { return gone_one(x) + third(x); }
#else
F static int new_one(long x) {
    if (x > 9) return first(x + 4) * 5;
    return second(x);
}
int caller(long x) { return new_one(x) + third(x); }
#endif

/* C alone: a function of its own, one of the compiler's runtime library by
   its reserved name, and one that is imported. */
#if LEVEL == 2
int brand_new(long x) {
    long sum = 0;
    for (long i = 0; i < x; i++) sum ^= fresh_import(i) << (i & 7);
    return sum;
}
int __cxa_example_only(long x) {
    long sum = 1;
    while (x) { sum *= x; x >>= 1; }
    return sum;
}
#endif
