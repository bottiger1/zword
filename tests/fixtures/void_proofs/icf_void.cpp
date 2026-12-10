// A void function template and an int function with identical code,
// folded by the linker's identical code folding (lld --icf=all). The int
// function is hidden, so a stripped image names the folded address only
// by the template's symbol, which encodes a void result.
template <class T> void store_both(T *p, T *q, T x) {
    T v = x * 3;
    *p = v;
    *q = v;
}
template void store_both<int>(int *, int *, int);

__attribute__((visibility("hidden"), noinline)) int store_both_ret(int *p, int *q, int x) {
    int v = x * 3;
    *p = v;
    *q = v;
    return v;
}

// Returns 3 * x, through a tail call of store_both_ret.
int api_both(int *p, int *q, int x) { return store_both_ret(p, q, x); }
