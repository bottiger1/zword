// One call in a try block with a dot product as its argument. What the
// handler stores is computed or held before the call and read by nothing
// else, so the body of the function has no use for it.

typedef float four __attribute__((vector_size(16), aligned(4)));

void act(float value);

int guarded(const four *a, const four *b, int *log, int tag) {
    four product = *a * *b;
    try {
        act(product[0] + product[1] + product[2]);
    } catch (...) {
        log[2] = tag;
        return -1;
    }
    return 0;
}

// The same around a call whose value is a register read whole after it.
four *kept(const four *a, const four *b, four *out, int *log, int tag) {
    four product = *a * *b;
    try {
        act(product[0] + product[1] + product[2]);
    } catch (...) {
        log[2] = tag;
        return 0;
    }
    *out = product;
    return out;
}
