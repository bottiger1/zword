#define FN __declspec(dllexport) __declspec(noinline)
int _fltused;
/* Built twice with one PDB: the linker leaves the first `struct Shop` in it. */
#ifdef FIRST
struct Shop { int open; int total; int spare; };
#else
struct Shop { int open; unsigned total; int added; int spare; };
#endif
FN unsigned again_read(struct Shop *s, int i) { s->open = i; s->spare = 5; return s->total * i; }
FN int again_next(struct Shop *s) { return s[1].open + s->spare; }
FN int again_local(int i) { struct Shop s; again_read(&s, i); return s.open + s.spare; }
