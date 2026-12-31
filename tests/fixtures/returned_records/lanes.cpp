#include <immintrin.h>
#include <math.h>
#include <cstdint>
#include <string.h>
#include <stdarg.h>
#define NI __attribute__((noipa,visibility("default")))
struct V2 { float x, y; }; struct P2 { int a, b; }; struct C8 { char c[8]; }; struct Tag {}; struct Dist : Tag { float v; }; union Num { double d; float f; }; union Lanes { float v[2]; double d; };
extern "C" int ext(int); extern "C" float st[8];
NI float len2(V2 v) { return v.x * v.x + v.y; }
NI float lenm(__m128 m) { m = _mm_mul_ps(m, m); return _mm_cvtss_f32(_mm_hadd_ps(m, m)) + m[3]; }
NI void sinkv(V2 v) { st[0] = v.x; st[1] = v.y; }
NI void sinkm(__m128 m) { _mm_storeu_ps(st, m); }
NI void sinkd(double d) { *(double *)(st + 4) = d; }
NI V2 mkv(int i) { return {st[i], st[i + 1]}; }
NI __m128 mkm(int i) { return _mm_loadu_ps(st + i); }
NI double mkd(int i) { return st[i] * 2.0; }
NI P2 mk(int i) { return {i * 3, i + 1}; }
NI C8 oc(int i) { C8 c; memset(&c, i * 5, 8); c.c[1] = 3; return c; }
NI float vsum(int n, ...) { va_list l; va_start(l, n); float s = 0; while (n--) s += va_arg(l, double); va_end(l); return s; }
#define L extern "C" NI
L float b1(V2 v, int c) { if (c) return sinf(v.x); return len2(v); }
L float b2(V2 v, int c) { return c ? sinf(v.x) + 1 : len2(v) * 2; }
L float b3(__m128 m, int c) { if (c) return sinf(_mm_cvtss_f32(m)); return lenm(m); }
L void b4(V2 v, int c) { if (c) st[7] = sinf(v.x); else sinkv(v); }
L void b5(__m128 m, int c) { if (c) st[7] = sinf(_mm_cvtss_f32(m)); else sinkm(m); }
L void b6(double d, int c) { if (c) st[7] = sinf(_mm_cvtss_f32(_mm_castpd_ps(_mm_set_sd(d)))); else sinkd(d); }
L void b7(int c) { V2 v = mkv(c); if (c > 2) st[7] = sinf(v.x); else sinkv(v); }
L void b8(int c) { __m128 v = mkm(c); if (c > 2) st[7] = sinf(_mm_cvtss_f32(v)); else sinkm(v); }
L void b9(int c) { double d = mkd(c); if (c > 2) st[7] = sinf(_mm_cvtss_f32(_mm_castpd_ps(_mm_set_sd(d)))); else sinkd(d); }
L void b10(int c, float *p) { V2 v = mkv(c); st[6] = sinf(v.x); sinkv(v); }
L float b11(int c, float f) { return vsum(2, sinf(f), (double)f); }
L float b12(__m128 m) { return lenm(m) + sinf(_mm_cvtss_f32(m)); }
L V2 b13(V2 v, int c) { if (c) st[3] = sinf(v.x); return v; }
L V2 b14(V2 v, int c) { if (c) { v = mkv(3); st[3] = sinf(v.x); } return v; }
L P2 p1(int c) { return mk(c); }
L P2 p2(int c) { P2 p = mk(c); ext(1); return p; }
L P2 p3(int c) { P2 p = mk(c); if (p.a > 7) return mk(p.b); return p; }
L P2 p4(int c) { C8 o = oc(c); P2 p; memcpy(&p, &o, 8); return p; }
L P2 p5(int c) { C8 o = oc(c); ext(2); P2 p; memcpy(&p, &o, 8); return p; }
L P2 p6(P2 *q, int c) { P2 p = c ? mk(c) : *q; q[1] = p; return p; }
L P2 p7(P2 *q) { static P2 g; g = *q; return g; }
L P2 p8(int c) { P2 p[4]; for (int i = 0; i < 4; i++) p[i] = mk(i + c); ext(3); return p[c & 3]; }
L long p9(int c) { P2 p = mk(c); return p.a + (long)p.b; }
L Dist q1(float a) { Dist d; d.v = a * 5; return d; }
L Num q2(float a) { Num n; n.d = a; return n; }
L Lanes q3(double a) { Lanes n; n.d = a * 2; return n; }
L Dist q4(Dist *a) { return *a; }
union Word { int i; float f; }; struct Half { _Float16 a, b; }; struct Wide { __m64 m; }; struct Four { int v[2]; }; struct Deep : Tag { Tag t; union { int i; float f; } u; };
L Word q5(float a) { Word w; w.f = a * 2; return w; }
L Word q6(Word *a) { return *a; }
L Half q7(Half *a) { return *a; }
L Wide q8(Wide *a) { return *a; }
L Wide q9(long a) { return {_mm_cvtsi64_m64(a * 3)}; }
L Lanes q10(Lanes *a) { return *a; }
L Four q11(int a) { return {{a, a + 1}}; }
L Deep q12(Deep *a, int c) { if (c) return *a; Deep d; d.u.i = c; return d; }
