/* kvset_a.c: a linker set gathered by a linker script (kvset.ld) into an
   output section named ".kv.set", which is not a C identifier, between
   bounds the script defines. kv_find walks the set from __kv_begin to the
   end kv_end (kvset_b.c) gives, so its code names only the set's start,
   where the first entry's symbol is one entry's size. kv_weight indexes a
   table in .rodata that no build changes, whose symbol gives its size.
   EDIT changes only the value of kv_mid. */
struct kv { int key; int val; };
#ifdef EDIT
#define MID 21
#else
#define MID 20
#endif
#define KV __attribute__((used, section(".kv.set"), aligned(8))) const struct kv
KV kv_lo = { 1, 10 };
KV kv_mid = { 2, MID };
KV kv_hi = { 3, 30 };
extern const struct kv __kv_begin[] __attribute__((visibility("hidden")));
const struct kv *kv_end(void);
int kv_find(int key)
{
    const struct kv *end = kv_end();
    for (const struct kv *at = __kv_begin; at < end; at++)
        if (at->key == key)
            return at->val;
    return -1;
}

static const int kv_weights[6] = { 2, 7, 1, 8, 2, 8 };
int kv_weight(unsigned key)
{
    return key < 6 ? kv_weights[key] : 0;
}
