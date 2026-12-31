// Classes passed by value under Microsoft x64. The caller makes a copy and
// passes its address, but for one of 1, 2, 4 or 8 bytes without a copy
// constructor (`Pair`), which is passed as its bytes. Built by cl, see build.sh.
#include "passed_classes.h"
#define FN extern "C" __declspec(dllexport) __declspec(noinline)
extern "C" { __declspec(dllexport) int kept[8]; __declspec(dllexport) Vec last; extern const int _fltused = 0; }

FN float dot(Vec a, Vec b) { return a.x * b.x + a.y * b.y + a.z * b.z; }
FN int odd(Odd o, int i) { return o.c[0] + o.c[2] * i; }
FN int six(int i, Six s) { return s.s[1] * i - s.s[2]; }
FN double big(Big b, float f) { return b.d * f + b.a + (double)b.n[2]; }
FN int made(int i, Made m) { return m.a * i + m.c; }
FN int changed(Made m, int i) { m.a += i; kept[1] = m.a; return m.a * m.b; }
FN Vec scaled(Vec v, float f) { v.x *= f; v.y *= f; v.z *= f; return v; }
FN int fifth(int a, int b, int c, int d, Made m, int e) { return a + b * 2 + c * 3 + d * 4 + m.b * 5 + e * 6; }
FN int pair(Pair p, int i) { return p.a * i + p.b; }
FN int copied(Copied c, int i) { return c.a * i + c.b; }

FN float use_dot(Vec *v, int i) { kept[2]++; return dot(v[i], v[i + 1]) + 1.0f; }
FN int use_made(int x) { Made m(x); kept[0]++; int r = made(x, m); return r + m.b; }
FN int use_changed(int x) { Made m(x); int r = changed(m, 3); return r + m.a; }
FN void use_scaled(Vec *v) { *v = scaled(*v, 2.0f); last = scaled(last, 0.5f); }
FN double use_big(int x) { Big b = { x, x * 0.5, { x, 2, x + 9 } }; return big(b, 1.5f) - big(b, 0.25f); }
FN int use_odd(int x) { Odd o = { { (char)x, 1, 5 } }; return odd(o, x); }
FN int use_fifth(int x) { return fifth(x, 1, 2, 3, Made(x), 4); }
FN int use_pair(int x) { Pair p = { x, 3 }; return pair(p, x + 1); }
FN int use_copied(int x) { Copied c(x); return copied(c, 5); }
typedef int (*Take)(int, Made);
FN int through(Take take, int x) { return take(x, Made(x + 1)) * 2; }
