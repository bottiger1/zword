// Results beside the check of the stack cookie (/GS), which stands between
// the last instruction that makes one and the return. Built by build.sh into
// cookie.dll.
#define API extern "C" __declspec(dllexport) __declspec(noinline)

extern "C" { volatile int steps; int table[16]; float kept; }

API void fill(char *b, int n) {
    for (int i = 0; i < n; i++) b[i] = (char)table[i & 15];
    steps = b[0];
}
API float limit(float *a, int n) {
    char t[64];
    fill(t, n);
    return a[n] > 1.0f ? 1.0f : 0.25f;
}
API float last_field(float *a, float *r, int n) {
    char t[32];
    fill(t, n);
    float *q = a + t[0];
    r[0] = q[1];
    if (q[2] > r[1]) { r[2] = q[3]; return q[3]; }
    return 0.0f;
}
API int whole(float *a, int n) { char t[32]; fill(t, n); a[0] = a[1] * 2.0f; return t[1]; }
API float *same(float *a, int n) { char t[32]; fill(t, n); a[0] = a[1] * 2.0f; return a; }
API void sum(float *a, int n) {
    char t[32];
    fill(t, n);
    float s = 0;
    for (int i = 0; i < n; i++) s += a[i];
    if (s > 1.0f) a[0] = s; else a[1] = 0.0f;
}
API void loop(float *a, float *b, int n) {
    char t[32];
    fill(t, n);
    float x = a[0], y = a[1];
    for (int i = 0; i < n; i++) { float w = x; fill(t, i); x = y * 0.5f; y = w; }
}
API void looked_at(volatile float *a, int n) { char t[32]; fill(t, n); a[0]; }
API void use(float *a, float *b, int n) { kept = limit(a, n) + last_field(a, b, n); steps = whole(a, n); }
