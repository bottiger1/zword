// Classes of 1 to 8 bytes that functions return under Microsoft x64: at the
// caller's address where they have a constructor, a private member or a base,
// in RAX where they are as C has them. Built by cl, see build.sh.
#include "returned_classes.h"
#define FN extern "C" __declspec(dllexport) __declspec(noinline)
extern "C" { __declspec(dllexport) int kept[8]; extern const int _fltused = 0; }
// `Later` is not complete here. The record of the type of `make` has the bit
// clear, and `make_later` below, which returns through memory, has the same record.
FN int is_set(Make make) { return make != 0; }
struct Later { int a; Later(int x) : a(x) { } };

FN Id make_id(int x) { return Id(x * 3); }
FN Pair make_pair(int x, int y) { return Pair(y, x + 1); }
FN Hidden make_hidden(int x) { return Hidden::of(x + kept[1]); }
FN Under make_under(int x) { Under u; u.a = x; u.b = kept[2] + x; return u; }
FN Dist make_dist(float x) { Dist d; d.v = x * 5.0f; return d; }
FN Mixed make_mixed(float x, int y) { return Mixed(x + 1.0f, y * 2); }
FN Num make_num(double x) { Num n; n.d = x * 2.0; return n; }
FN Small make_small(int x) { return Small(x - 1); }
FN Later make_later(int x) { return Later(x + 7); }
FN Flag make_flag(int x) { return Flag(x > 4); }
FN const Mixed make_const(float x) { return Mixed(x, 3); }
FN Plain make_plain(int x, int y) { Plain p = { y, x }; return p; }
FN Reals make_reals(float x, float y) { Reals r = { y, x }; return r; }
FN Word make_word(float x) { Word w; w.f = x * 2.0f; return w; }

FN int use_id(int x) { kept[0]++; return make_id(x).a + make_id(x + 1).a * 2; }
FN int use_pair(int x) { Pair p = make_pair(x, 4); if (p.a > 3) kept[3] = p.b; return p.a - p.b; }
FN int use_hidden(int x) { Hidden h = make_hidden(x); kept[4] = x; return h.sum(); }
FN int use_under(int x) { Under u = make_under(x); return u.b * u.a; }
FN float use_dist(float x) { return make_dist(x).v + 1.5f; }
FN int use_mixed(float x) { Mixed m = make_mixed(x, 9); return m.f > 2.0f ? m.i : kept[5]; }
FN double use_num(double x) { return make_num(x).d - 1.0; }
FN int use_small(int x) { return make_small(x).s * 7; }
FN int use_later(Make make, int x) { return make(x).a + make_later(x).a; }
FN int use_plain(int x) { Plain p = make_plain(x, 6); return p.a * 3 + p.b; }
FN Pair pass_on(int x) { return make_pair(x + 1, x); }
FN void store_pair(Pair *to, int x) { *to = make_pair(x, x * 2); }
FN Pair chosen(int x) { if (x > 5) return make_pair(x, 1); return Pair(x, x); }
FN int use_flag(int x) { return make_flag(x).set ? x : -x; }
FN float use_const(float x) { return make_const(x).f - 2.0f; }
FN void two(int *out, int x) { Pair p = make_pair(x, 1), q = make_pair(p.a, x); out[0] = p.b + q.a; out[1] = q.b; }
