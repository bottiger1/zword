// Functions whose only caller ignores their result. `held` keeps what the
// first call of `note` returned in a callee-saved register across the
// second call and moves it to RAX for its return; `one` returns a constant
// after its call. `dropped` returns nothing: RAX still holds what `note`
// returned when it stores and returns.
#define HIDDEN __attribute__((visibility("hidden"), noinline))
#define EXPORT __attribute__((visibility("default")))

__attribute__((visibility("hidden"))) volatile long g_total;
__attribute__((visibility("hidden"))) volatile long g_last;

HIDDEN long note(long value) {
    g_total = g_total + value;
    return g_total;
}

HIDDEN long held(long value) {
    long first = note(value);
    note(2);
    return first;
}

HIDDEN long one(long value) {
    note(value);
    return 1;
}

HIDDEN void dropped(long value) {
    note(value);
    g_last = value;
}

EXPORT long entry(long value) {
    held(value);
    one(value);
    dropped(value);
    return g_total;
}

// Hands its argument on to an import only: what the import reads is not
// known, so `pass_on`'s reads show no argument, and `via`, which hands
// its own argument on unchanged, calls it as `pass_on(?)`.
extern long ext_read(long value);

HIDDEN long pass_on(long value) {
    return ext_read(value);
}

EXPORT long via(long value) {
    long result = pass_on(value);
    g_last = result;
    return result;
}
