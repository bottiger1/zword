// A function that returns an int, by calls that write XMM0 as well. Built by
// build.sh into int_results.dll.
extern "C" int _fltused = 0;

#define API extern "C" __declspec(dllexport)
#define APART __declspec(noinline)

struct Node {
    int count;
    float a;
    int kind;
    float b;
    int keys[8];
};

int rounds;
int total;
float limit;

APART float scaled(float x) {
    rounds++;
    return x * 0.25f + 1.0f;
}
APART int settle(Node *n) {
    n->a = n->b * 0.5f;
    rounds++;
    return n->count;
}
APART int settle_keys(Node *n, int k) {
    n->b = n->a * 0.25f + (float)(k & 7);
    rounds--;
    return n->keys[k & 3];
}
APART void add(int k) { total += k; }
APART int taken(int k) {
    rounds += k;
    return (rounds & 3) - 1;
}

// The numbers the calls leave in XMM0 reach the return beside one the
// function loaded for a comparison.
API int tallied(Node *n, int k, int m, float x) {
    int r = 0;
    if (n->count > 3) return settle_keys(n, m);
    if (m & 256) scaled(m > 8 ? limit : (&n->b)[k & 3]);
    if (n->count <= 0) r = settle(n);
    if (m & 256) {
        add(n->keys[k & 3]);
        if (n->b > 50.0f) return taken(k);
    } else if (!(n->a > x)) {
        scaled((&n->b)[k & 3]);
    }
    return r;
}
