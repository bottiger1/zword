/* `place` ends in a jump to `settle`. Both have a structure of their own at
 * rsp + 0x20, and both store the sum they count in its first member: `place`
 * only if its second node says so. Synthetic. */
typedef unsigned long long u64;
typedef struct { float x, y, z; } Spot;
typedef struct { u64 key; u64 x, y; u64 rest[2]; u64 flags; } Node;

int _fltused;
volatile u64 seen[64];
volatile float last;

__declspec(noinline) u64 mix(u64 x) {
    seen[x & 63] ^= x * 7 + 3;
    return x * 5 + seen[(x + 1) & 63];
}

__declspec(noinline) u64 turn(const Spot *a, Spot *r) {
    r->x = a->y * 2 + last;
    r->y = a->z - a->x;
    r->z = a->x;
    return (u64)(long long)a->x;
}

__declspec(noinline) u64 settle(float sum, Node *node) {
    Spot s, a, b;
    volatile u64 kept[1];
    u64 e, r = 0;
    kept[0] = seen[2];
    e = mix(1);
    s.y = 3.0f;
    s.z = 1;
    if (node->flags & 1) sum += (float)node->flags;
    s.x = sum;
    r += turn(&s, &a);
    turn(&s, &b);
    return r + (u64)a.y + e;
}

__declspec(dllexport) u64 place(Node *node, Node *other, u64 n, u64 m) {
    Spot s, a;
    u64 i, t = n, w = m, x = 1, y = 2;
    float sum;
    if (!node || node->key == n) return 1;
    sum = (float)node->x + (float)n;
    if (other->flags & 2) {
        s.x = sum;
        s.y = (float)other->flags;
        s.z = 2;
        turn(&s, &a);
    }
    for (i = 0; i < (m & 7); i++) {
        t += mix(w);
        w ^= mix(t);
        x += mix(w);
        y ^= mix(x + t);
        sum += (float)node->flags;
    }
    node->key = t + w + x + y;
    return settle(sum, node);
}
