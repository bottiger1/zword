/* A structure that gains a member at the front (EDIT_field), read by
 * t_cold only on its rare path, which gcc puts in t_cold.cold, and by
 * t_hot on its common path. Both reads move 8 bytes. */
struct rec {
#ifdef EDIT_field
    long added;
#endif
    long id;
    long size;
    long flags;
};

extern void log1(const char *s, long v) __attribute__((cold));
extern void abort_(int) __attribute__((cold, noreturn));
extern long ext(long);
#define U(x) __builtin_expect(!!(x), 0)

__attribute__((noinline)) long t_cold(struct rec *r, long a) {
    long v = ext(a);
    if (U(v < 0)) {
        log1("bad", r->flags);
        abort_(3);
    }
    return v + 1;
}

__attribute__((noinline)) long t_hot(struct rec *r, long a) {
    long v = ext(a);
    if (U(v < 0)) {
        log1("bad2", v);
        abort_(4);
    }
    return v + r->size;
}
