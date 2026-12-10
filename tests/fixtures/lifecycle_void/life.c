// Functions the loader calls from the lifecycle arrays, each leaving what
// `note` returned in RAX: `setup` (.init_array) ends with a tail call,
// `teardown` (.fini_array) with a store after the call. `hooked` is also
// in .init_array, but a global holds its address too. `again` is in
// .init_array and `entry` calls it too, ignoring the result.
#define HIDDEN __attribute__((visibility("hidden"), noinline))
#define EXPORT __attribute__((visibility("default")))

__attribute__((visibility("hidden"))) volatile long g_total;
__attribute__((visibility("hidden"))) volatile long g_flag;

HIDDEN long note(long value) {
    g_total = g_total + value;
    return g_total;
}

__attribute__((constructor, noinline)) static void setup(void) {
    g_flag = 1;
    note(3);
}

__attribute__((destructor, noinline)) static void teardown(void) {
    note(g_flag);
    g_flag = 0;
}

__attribute__((constructor, noinline)) static void hooked(void) {
    note(5);
}

__attribute__((constructor, noinline)) static void again(void) {
    note(7);
    g_flag = 2;
}

__attribute__((visibility("hidden"))) void (*volatile g_hook)(void) = hooked;

EXPORT long entry(long value) {
    g_hook();
    again();
    return note(value);
}
