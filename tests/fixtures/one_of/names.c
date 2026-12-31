/* Functions of equal code that share their names with other things of C: a
 * parameter, a member and a structure's tag. The linker leaves one of each
 * group. */
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#define EXPORT __declspec(dllexport)
int _fltused = 0;
#else
#define NOINLINE __attribute__((noinline))
#define EXPORT __attribute__((visibility("default")))
#endif

/* Two kinds of a message, known by their common beginning. */
struct shape { int kind, a, b; };
struct label { int kind, width, extra; };
NOINLINE int shape_sum(const struct shape *s) { return s->a * 13 + s->b; }
NOINLINE int label_len(const struct label *l) { return l->width * 13 + l->extra; }
EXPORT int measure(const struct shape *s) {
    if (s->kind == 1) return label_len((const struct label *)s) + 100;
    return s->a;
}
EXPORT int use_shape_sum(const struct shape *s) { return shape_sum(s) + 200; }

/* A structure and a function of one name, as stat. */
struct usage { int a, b, c; };
struct quota { int a, b, c; };
NOINLINE int usage(int id, void *to) { ((int *)to)[1] = id * 57; return id + 1; }
NOINLINE int quota(int id, void *to) { ((int *)to)[1] = id * 57; return id + 1; }
struct box { struct usage *of; int usage, quota; };
EXPORT int with_tags(struct box *b) {
    struct usage *u = b->of;
    int n = usage(b->usage, u);
    return n * u->b + b->quota;
}
EXPORT int with_parameters(int usage, int quota, struct box *b) {
    extern int with_tags(struct box *);
    return with_tags(b) * usage + quota;
}
EXPORT int by_usage(int id, int usage) { return quota(id, 0) * usage + id; }
EXPORT int by_quota(int id, int quota) { return usage(id, 0) * quota + id; }

/* The names of a function pointer. */
typedef int (*Fill)(int, void *);
EXPORT int calls_usage(int id, Fill usage) { return quota(id, 0) * usage(id, 0) + id; }
EXPORT int calls_quota(int id, Fill quota) { return usage(id, 0) * quota(id, 0) + id; }

/* The address of one. */
EXPORT Fill give(int which) { return which ? usage : (Fill)with_tags; }
struct plan { Fill first, second; int usage; };
EXPORT void store(struct plan *p, int n) { p->first = quota; p->usage = n; }
