// `first` is the first function of the code segment, so the program
// header that maps the segment holds its address. `entry` calls it and
// ignores the result, which is what `note` left in RAX.
#define HIDDEN __attribute__((visibility("hidden"), noinline))

__attribute__((visibility("hidden"))) volatile long g_total;

HIDDEN long note(long value);

HIDDEN long first(void) {
    long result = note(1);
    g_total = 0;
    return result;
}

HIDDEN long note(long value) {
    g_total = g_total + value;
    return g_total;
}

__attribute__((visibility("default"))) long entry(long value) {
    first();
    return note(value);
}
