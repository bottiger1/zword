/* cl /O2: `vi` is 16 bytes ending in a jump to `zz_geti`, which the
   linker (ordering by name) places right after it, with no int3 between. */
#define EXPORT __declspec(dllexport)
#define NOINLINE __declspec(noinline)
struct s { int a, b; char c; int d; };
int zz_geti(struct s *p);
EXPORT void vi(struct s *p) { p->c = 0; p->d = 1; zz_geti(p); }
NOINLINE int zz_geti(struct s *p) { p->a += 3; return p->a * 2; }
EXPORT int use(struct s *p) { return p->a; }
