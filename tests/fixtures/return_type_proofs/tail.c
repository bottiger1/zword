/* cl /O2: `vc` ends in `jg zz_geti; ret`, a conditional tail jump to an
   unnamed leaf the linker placed past `vd`, which ends in `jmp zz_getj`
   to the leaf right after it (no int3 between). */
#define EXPORT __declspec(dllexport)
#define NOINLINE __declspec(noinline)
struct s { int a, b; char c; int d; };
int zz_geti(struct s *p);
int zz_getj(struct s *p);
EXPORT void vc(struct s *p) { p->c = 0; if (p->b > 2) zz_geti(p); }
NOINLINE int zz_geti(struct s *p) { p->a += 3; return p->a * 2; }
EXPORT void vd(struct s *p) { p->c = 1; p->d = 1; zz_getj(p); }
NOINLINE int zz_getj(struct s *p) { p->a += 5; return p->a * 3; }
EXPORT int use(struct s *p) { return p->a; }
