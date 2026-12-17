/* kvset_b.c: where the linker set ".kv.set" of kvset_a.c ends. */
struct kv { int key; int val; };
extern const struct kv __kv_end[] __attribute__((visibility("hidden")));
const struct kv *kv_end(void) { return __kv_end; }
