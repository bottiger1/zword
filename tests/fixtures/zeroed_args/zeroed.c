// A callee that zeroes an argument register for a call of its own (`xor
// ecx, ecx`) reads only its first parameter, and a wrapper hands it its
// own first argument without setting any register.
#define HIDDEN __attribute__((visibility("hidden"), noinline))
#define EXPORT __attribute__((visibility("default")))

struct item {
    long key;
    long left;
    long right;
};

__attribute__((visibility("hidden"))) volatile long g_sum;

// Four arguments, the last one an int.
HIDDEN void record(long a, long b, struct item *c, int d) {
    g_sum = a + b + c->key + d;
}

// Reads only `item`; the call passes 0 as its fourth argument.
HIDDEN void visit(struct item *item) {
    if (item->key != 0)
        record(item->left, item->right, item, 0);
    g_sum = g_sum + 1;
}

// Hands its argument on unchanged.
HIDDEN void forward(struct item *item) {
    visit(item);
    g_sum = g_sum * 3;
}

EXPORT long entry(struct item *item) {
    forward(item);
    return g_sum;
}
