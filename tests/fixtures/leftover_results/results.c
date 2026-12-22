/* Functions of known return types whose last RAX the compiler set for
 * something else, or for the result. Built by build.sh; never run. */
#define API __declspec(dllexport)
#define OTHER __declspec(noinline)

struct item {
    int count;
    int limit;
    struct item *next;
    unsigned char on;
};

volatile long seen;

/* Other functions the ones below call. */
OTHER int length(struct item *p) {
    int n = 0;
    for (; p; p = p->next)
        n += p->count;
    seen = n;
    return n;
}
OTHER unsigned char ready(struct item *p) {
    seen = p->limit;
    return p->count < p->limit;
}

/* void: RAX holds what a load, a call or a loop left. */
API void v_copy_count(struct item *p, struct item *q) {
    int n = p->count;
    q->count = n;
    q->limit = n + 1;
}
API void v_call_then_store(struct item *p) {
    int n = length(p);
    p->limit = n;
    p->on = 1;
}
API void v_two_paths(struct item *p) {
    if (p->on) {
        int n = length(p);
        p->count = n;
    } else {
        int n = p->limit;
        p->count = n * 2;
        p->limit = n + 7;
    }
}
API void v_walk(struct item *p) {
    while (p) {
        struct item *next = p->next;
        if (ready(p))
            p->count = 0;
        p = next;
    }
}

/* A result: RAX is set for the return, or is the last call's. */
API int r_last_call(struct item *p) {
    p->on = 0;
    return length(p);
}
API int r_old_count(struct item *p) { return p->count++; }
API int r_next_limit(struct item *p) { return ++p->limit; }
API struct item *r_find(struct item *p, int count) {
    while (p && p->count != count)
        p = p->next;
    return p;
}
API int r_zero(struct item *p) {
    p->count = 0;
    p->limit = 0;
    return 0;
}

/* A byte: `mov al, 1` leaves the bits above it. */
API unsigned char b_check(struct item *p, struct item *q) {
    if (!ready(p))
        return 0;
    if (q->count == 4)
        return 1;
    q->limit = length(q);
    return 1;
}

/* A 32-bit counter kept in a preserved register over a call. */
API void v_each(struct item **all, int count) {
    int i;
    for (i = 0; i < count; i++)
        length(all[i]);
}

/* A load that a test reads as it is and a wider value takes. */
API unsigned long long r_limit_or_next(struct item *p) {
    unsigned int limit = p->limit;
    unsigned long long n = limit;
    if (limit == 77)
        n = (unsigned long long)p->next;
    p->next = (struct item *)(n * 3);
    p->on = 1;
    seen = 5;
    return n;
}
