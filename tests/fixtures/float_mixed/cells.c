#ifdef _MSC_VER
int _fltused;
#define X __declspec(dllexport)
#else
#define X __attribute__((visibility("default")))
#endif
/* one word of an array of numbers and integers */
typedef union { float f; unsigned u; } cell;
/* three numbers and one integer */
X float most(const cell *p, long long i, long long j, unsigned *out) {
    *out = p[i].u >> 3;
    return p[j].f * p[0].f + p[j + 1].f;
}
/* one number and one integer */
X float tie(const cell *p, long long i, long long j, unsigned *out) {
    *out = p[i].u >> 3;
    return p[j].f * 0.5f;
}
/* one number and two integers */
X float least(const cell *p, long long i, long long j, unsigned *out) {
    *out = (p[i].u >> 3) + (p[i + 1].u >> 5);
    return p[j].f * 0.5f;
}
/* four numbers, one integer, and one word only copied, as an integer */
X float copied(const cell *p, long long i, long long j, unsigned *out) {
    out[0] = p[i].u >> 3;
    out[4] = p[i + 7].u;
    return p[j].f * p[0].f + p[j + 1].f * p[1].f;
}
