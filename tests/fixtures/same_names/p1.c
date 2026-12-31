#define FN __declspec(dllexport) __declspec(noinline)
int _fltused; __declspec(dllexport) int kept[4];
struct S { double w; int id; int n; };
struct Box { int k; struct S s; struct S *p; struct S t[2]; };
FN int p1_read(struct S *s, int i) { return s->id * i + s->n; }
FN void p1_write(struct S *s, int i) { s->w = i; s->id = i + 1; s->n = 7; }
FN int p1_local(int i) { struct S s; p1_write(&s, i); return s.id + s.n * i; }
FN int p1_array(int i) { struct S a[4]; int j, t = 0; for (j = 0; j < 4; j++) p1_write(&a[j], i + j); for (j = 0; j < 4; j++) t += a[j].id * a[j].n; return t; }
FN int p1_box(struct Box *b, int i) { b->s.n = i; b->p->id = i; return b->t[1].id + b->k; }
/* As large as the one of p2.c, and `k` and `d` in the same places. */
struct T { int k; int num; double d; };
FN int p1_same(struct T *t, int i) { t->k = i; t->d = 1.0; return t->num; }
enum E { FEW = 1, MANY = 2 };
FN int p1_enum(enum E e, int i) { return e == MANY ? i : 3; }
