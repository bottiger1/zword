// A cleanup whose landing pad GCC moves to a `.cold` part of the function.
struct Guard {
    int *slot;
    explicit Guard(int *s) : slot(s) { ++*slot; }
    ~Guard() { --*slot; }
};
extern void step(int *counter, int k);
extern "C" __attribute__((visibility("default"), noinline)) int run_steps(int *counter, int n) {
    Guard g(counter);
    for (int i = 0; i < n; i++) step(counter, i);
    return *counter;
}
