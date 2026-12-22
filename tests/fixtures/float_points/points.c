#ifdef _MSC_VER
int _fltused;
#define X __declspec(dllexport)
#else
#define X __attribute__((visibility("default")))
#endif
/* arrays of floats */
X float dot3(const float *a, const float *b) { return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]; }
X void scale(float *p, long long n, float k) { long long i; for (i = 0; i < n; i++) p[i] = p[i] * k; }
X float row(const float *p, long long i) { return p[i * 3 + 1] - p[i * 3 + 2]; }
X double rowd(const double *p, long long i, double k) { return p[i * 5 + 1] * k + p[i * 5 - 1]; }
X void grid(float *m, long long i, float v) { m[i * 4 + 3] = v + m[i * 4]; }
/* a structure that is not all floats */
struct mixed { int n; float x, y; short s; };
X float mixed(struct mixed *m) { m->n++; m->s = 3; return m->x * m->y; }
/* one word read as a number and as an integer */
X float bits(const float *p, unsigned *out) { *out = *(const unsigned *)&p[1] >> 23; return p[0] + p[1]; }
/* a small integer among floats */
struct tagged { float x; int kind; float y; };
X void tag(struct tagged *t, float v) { t->x = v; t->kind = 2; t->y = v * t->x; }
/* a pointer kept in a variable, and one that may be null */
X float sum(const float *p, const float *end) { float s = 0; while (p != end) { s += *p; p += 2; } return s; }
X void clear(float *p, float v) { if (p) { p[0] = v * 2; p[1] = 0; p[2] = 0; } }
/* negative index */
X float back(const float *p) { return p[-1] * p[0] + p[-2]; }
/* 8 bytes moved as one integer beside floats */
X void pair(float *d, const float *s) { *(long long *)d = *(const long long *)s; d[2] = s[2] * d[3]; }
/* one element of a row: the row's index is not kept */
X float cell(const float *p, long long i, float k) { return p[i * 3 + 1] * k; }
