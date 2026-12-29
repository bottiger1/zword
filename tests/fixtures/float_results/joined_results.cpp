// Results in XMM0 beside values RAX holds for other work, and results of
// several calls that one place reads. Built by build.sh into
// joined_results.dll.
extern "C" int _fltused = 0;

#define API extern "C" __declspec(dllexport)
#define APART __declspec(noinline)

struct Node {
    unsigned short flags;
    unsigned char kind;
    int count;
    float a, b;
    int keys[8];
};

int rounds;

// The test moves its mask into RAX, which no path returns.
API float weight_of(Node *n, float x) {
    if (n->flags & 0x100) return 0.0f;
    if (n->a > x) return n->a * x;
    return x + 1.0f;
}

// The mask of the test is what the function returns on that path, and the
// number is read because it is volatile.
API int mask_of(Node *n, volatile float *seen) {
    if (n->flags & 0x100) {
        *seen;
        return 0x100;
    }
    return n->count;
}

// The counter is the result; the number is read because it is volatile.
API int place_of(Node *n, int key, volatile float *seen) {
    int i;
    for (i = 0; i < n->count; i++) {
        if (n->keys[i] == key) break;
    }
    *seen;
    return i;
}

APART float half(int k) {
    rounds++;
    return (float)k * 0.5f;
}
APART float left_of(Node *n, int k) {
    rounds ^= k;
    return n->a - (float)k;
}

// The second call replaces the result of the first on one path.
API void add_corrected(Node *n, int k) {
    float v = half(k);
    if (n->kind == 5) v = left_of(n, k);
    if (n->kind == 7) v = v - n->a;
    n->b = v > n->b ? v : n->b;
}

APART int settle(Node *n) {
    n->a = n->b * 0.5f;
    rounds++;
    return n->count;
}
APART int settle_keys(Node *n) {
    n->b = n->a * 0.25f;
    rounds--;
    return n->keys[n->count];
}

// What the calls leave in XMM0 is no result: XORPS clears the register.
API int settled(Node *n) {
    int r = settle(n);
    if (n->flags & 1) r = settle_keys(n);
    if (n->a != 0.0f) n->kind = 2;
    return r;
}
