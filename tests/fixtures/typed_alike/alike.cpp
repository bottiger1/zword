// Two types without a name of their own that look alike. See README.md.
#ifdef _MSC_VER
#define EX extern "C" __declspec(dllexport) __declspec(noinline)
#define NI __declspec(noinline)
#else
#define NI __attribute__((noipa))
#define EX extern "C" __attribute__((noipa))
#endif
extern "C" int sink; int sink;
typedef struct { float x, y; } An; typedef struct { float x, y; } Bn; struct Wa { An a; int n; }; struct Wc { Bn b; An a; }; union Uu { An a; Bn b; }; struct Wu { Uu u; int n; };
NI int an(An &a) { return (int)a.x + 1; } NI int an(Bn &a) { return (int)a.x + 100; }
EX int a0(Wu *w) { return an(w->u.a) + 1; } EX int a1(Wu *w) { return an(w->u.b) + 1; } EX int a2(Wc *w) { return an(w->a) + 1; } EX int a3(Wc *w) { return an(w->b) + 1; } EX int a4(Wa *w) { return an(w->a) + 1; }
typedef enum { A1 } Ae; typedef enum { A2 } Be; struct We { Ae a; int n; }; NI int ae(Ae &a) { return a + 1; } NI int ae(Be &a) { return a + 100; } EX int b0(We *w) { return ae(w->a) + 1; } EX int b1(We *w) { return ae((Be &)w->a) + 1; }
// The same in an unnamed namespace, as template arguments that print alike, and with a name.
namespace { struct Un { float x, y; }; } NI int un(Un &a) { return (int)a.x + 1; } NI int un(const Un &a) { return (int)a.x + 100; } struct Wx { Un a; int n; }; EX int c0(void *w) { return un(((Wx *)w)->a) + 1; }
template <auto N> struct Au { float x, y; }; union Ux { Au<1> a; Au<1L> b; }; struct Wu2 { Ux u; int n; }; NI int au(Au<1> &a) { return (int)a.x + 1; } NI int au(Au<1L> &a) { return (int)a.x + 100; }
EX int d0(Wu2 *w) { return au(w->u.a) + 1; } EX int d1(Wu2 *w) { return au(w->u.b) + 1; }
struct Na { float x, y; }; struct Nb { float x, y; }; union Un2 { Na a; Nb b; }; struct Wm { Un2 u; int n; }; NI int na(Na &a) { return (int)a.x + 1; } NI int na(Nb &a) { return (int)a.x + 100; }
EX int e0(Wm *w) { return na(w->u.a) + 1; } EX int e1(Wm *w) { return na(w->u.b) + 1; }
#ifdef _MSC_VER
extern "C" int _fltused = 0;
#endif
