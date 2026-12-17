// A table of function pointers in read-only data whose address alone the
// code takes. Built as a position-dependent executable, the table holds
// the function's address itself, with no relocation to say so; the
// function is placed where that address's low bytes are a printable
// character and a NUL (0x410050 reads as "P"), or not (0x410080).
__attribute__((noinline, section(".pt_fn"))) int pt_target(int x)
{
    return x * 3 + 1;
}

static int (*const pt_table[2])(int) = { pt_target, 0 };

__attribute__((noinline)) int pt_call(int (*const *table)(int), int x)
{
    __asm__("" : "+r"(table));
    return table[0](x);
}

int pt_take(int x)
{
    return pt_call(pt_table, x);
}
