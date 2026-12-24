// Built with /O2.
struct S { int id; float a, b, c, d; int n; };
extern "C" double fabs(double);
#pragma intrinsic(fabs)

// `same` only hands its number back and `left` does not use it.
static __declspec(noinline) float same(float x, S *s) { s->n = 1; return x; }
static __declspec(noinline) float half(float x, float y, S *s) { return x * y + s->d; }
static __declspec(noinline) float left(S *s, float x, int k) {
    float t = half(0.5f * s->a, s->b, s);
    if (k > 2) return s->b;
    s->b = s->a;
    return s->b;
}
static __declspec(noinline) int scaled(float y, S *s) { return (int)(y * s->b); }

extern "C" __declspec(dllexport) float in_place(S *s, float x, float y, int k) {
    float t = same(s->a, s);
    s->b = t;
    return t;
}
extern "C" __declspec(dllexport) void unread(S *s, float x, float y, int k) {
    float t = left(s, (float)fabs(1.0f * s->c), s->id);
    float u = (float)scaled(y, s);
    s->d = (t + u) * -3.0f;
}
extern "C" __declspec(dllexport) float own(S *s, float x, float y, int k) {
    float t = left(s, x, s->id);
    return t + (float)scaled(y, s);
}

// The conversion takes the number, not its bits.
extern "C" __declspec(dllexport) int whole(S *s, float x, float y, int k) {
    float t = s->c < s->a + y ? s->c - x : 0.25f + s->a;
    return (int)(float)fabs(((t * y) + 0.0f) * (x * s->a) * (100.0f * s->a)) + k;
}
