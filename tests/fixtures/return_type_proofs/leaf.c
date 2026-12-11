/* A function that ends in a jump to a leaf the image gives no unwind
   entry, placed after int3 padding at a 4-byte boundary (MSVC /O1). */
static long g_slot;
static long g_key;
static long g_count;

static __declspec(noinline) long swap_slot(long value)
{
    long old = g_slot ^ g_key;
    g_slot = value ^ g_key;
    return old;
}

static void handler(void) { }

/* void: RAX is what swap_slot leaves. */
__declspec(dllexport) void install(void)
{
    g_key = (long)(__int64)&g_key;
    g_count = g_count + 1;
    swap_slot((long)(__int64)handler);
}
