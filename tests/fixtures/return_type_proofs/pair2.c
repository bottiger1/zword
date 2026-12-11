/* System V two-register results the code or the callers prove: vector
   math in XMM0:XMM1, a mixed RAX and XMM0 result, and a RAX:RDX result
   one path of which hands on a callee's pair, proven by its caller. */
#define EXPORT __attribute__((visibility("default"), noinline))
/* Callers outside the image may call an exported function: the callers'
   evidence is of local ones. */
#define LOCAL static __attribute__((noipa))
struct v3 { float x, y, z; };
struct ld { long a; double b; };
struct ll { long a, b; };
EXPORT struct v3 v_add(struct v3 a, struct v3 b) {
    struct v3 r = { a.x + b.x, a.y + b.y, a.z + b.z };
    return r;
}
EXPORT struct v3 v_scale(const struct v3 *a, float s) {
    struct v3 r = { a->x * s, a->y * s, a->z * s };
    return r;
}
EXPORT struct ld r_ld(long a, double d) { struct ld r = { a + 1, d * 2.0 }; return r; }
LOCAL struct ll mk(long a) { struct ll r = { a * 3, a ^ 5 }; return r; }
LOCAL struct ll w_some(long a) {
    if (a < 0) { struct ll r = { 0, a }; return r; }
    struct ll r = mk(a);
    r.a += 1;
    return r;
}
EXPORT long use_some(long a) { struct ll r = w_some(a); return r.a ^ r.b; }
/* The same, but its caller reads RAX alone: nothing proves the pair. */
LOCAL struct ll w_none(long a) {
    if (a < 0) { struct ll r = { 0, a }; return r; }
    struct ll r = mk(a + 7);
    r.a += 1;
    return r;
}
EXPORT long use_none(long a) { return w_none(a).a; }
