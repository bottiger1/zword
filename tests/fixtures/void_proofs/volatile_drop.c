// Functions that end with a volatile read whose value no caller uses.
// The read is a memory access the code makes (a device register, say);
// a text that drops it describes other code.
__attribute__((visibility("hidden"))) volatile long g_status;
__attribute__((visibility("hidden"))) volatile long g_other;

// Called only by the loader (.init_array).
__attribute__((constructor, noinline)) static long poll_at_load(void) { return g_status; }
__attribute__((constructor, noinline)) static void other_at_load(void) { g_other = 1; }

// Called directly; the caller ignores the result.
__attribute__((visibility("hidden"), noinline)) long poll(void) { return g_status; }

__attribute__((visibility("default"))) int touch(void) {
    poll();
    return 0;
}
