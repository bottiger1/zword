// A constructor and an int function with identical code, folded by
// lld --icf=all; the int function is hidden, so a stripped image names
// the folded address only by the constructor's symbols.
struct Pair {
    int a, b;
    Pair(int v);
};
Pair::Pair(int v) {
    int t = v * 3;
    a = t;
    b = t;
}

__attribute__((visibility("hidden"), noinline)) int fill_pair(int *p, int v) {
    int t = v * 3;
    p[0] = t;
    p[1] = t;
    return t;
}

// Returns 3 * v, through a tail call of fill_pair.
int api_fill(int *p, int v) { return fill_pair(p, v); }
