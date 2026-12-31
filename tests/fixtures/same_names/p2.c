#define FN __declspec(dllexport) __declspec(noinline)
extern __declspec(dllexport) int kept[4];
struct S { int a, b, c; };
struct Crate { int k; struct S s; struct S *p; struct S t[2]; };
__declspec(dllexport) struct S p2_one = { 1, 2, 3 };
__declspec(dllexport) struct S p2_all[3];
__declspec(dllexport) struct S *p2_at;
FN int p2_read(struct S *s, int i) { return s->a * i + s->c; }
FN void p2_write(struct S *s, int i) { s->a = i; s->b = i + 1; s->c = 7; }
FN int p2_local(int i) { struct S s; p2_write(&s, i); return s.b + s.c * i; }
FN int p2_array(int i) { struct S a[4]; int j, t = 0; for (j = 0; j < 4; j++) p2_write(&a[j], i + j); for (j = 0; j < 4; j++) t += a[j].b * a[j].c; return t; }
FN int p2_crate(struct Crate *b, int i) { b->s.c = i; b->p->b = i; return b->t[1].b + b->k; }
FN int p2_global(int i) { p2_one.c = i; p2_all[1].b = i; p2_at->c = 5; return p2_all[2].c + p2_one.b; }
FN struct S *p2_find(int i) { return &p2_all[i]; }
FN int p2_result(int i) { struct S *s = p2_find(i); s->b = i; return s->c; }
FN int p2_cast(void *v, int i) { struct S *s = (struct S *)v; s[i].b = 3; return s[i].c; }
FN int p2_value(struct S s, int i) { return s.a * i + s.b; }
FN struct S p2_make(int i) { struct S s; s.a = i; s.b = 2; s.c = 3; return s; }
FN int p2_use(int i) { struct S s = p2_make(i); return p2_value(s, i) + s.c; }
struct T { int k; float part; double d; };
FN float p2_same(struct T *t, int i) { t->k = i; t->d = 1.0; return t->part; }
enum E { FEW = 1, LOTS = 2 };
FN int p2_enum(enum E e, int i) { return e == LOTS ? i : 3; }
