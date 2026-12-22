/* Functions whose stack slots the `--readable` text shows as variables. The
 * callees are other modules', so nothing is known of what they reach. */
typedef unsigned int u32;
typedef unsigned long long u64;
#ifdef _MSC_VER
#include <malloc.h>
#include <stdarg.h>
#define EXPORT __declspec(dllexport) __declspec(noinline)
#define alloca _alloca
#else
#define EXPORT __attribute__((visibility("default"), noinline))
#define alloca __builtin_alloca
#endif

u64 use(void *);
u64 use_two(void *, void *);
void fill(void *, u32);
u64 sum(const u32 *, const u32 *);
u64 down(const u32 *end);
u64 other(u64);
u64 five(u64, u64, u64, u64, u64);
u64 eight(u64, u64, u64, u64, u64, u64, u64, u64);

/* A local of 4 bytes whose address goes to a callee: MSVC puts it in a home
 * slot. */
EXPORT u64 home_local(u32 a, u32 b) {
    u32 local = a + b;
    return use(&local) + local;
}

/* The parameter in its own home slot. */
EXPORT u64 home_parameter(u64 a, u64 b) {
    u64 sum = use(&b);
    return sum + a + b;
}

/* An array of 8 bytes in a home slot, handed on with its end. */
EXPORT u64 home_range(u32 a, u64 b) {
    u32 pair[2];
    pair[0] = a;
    pair[1] = a ^ 5;
    return sum(pair, pair + 2) + pair[0] + b;
}

/* Only the end goes to the callee, which reads down from it. */
EXPORT u64 home_end(u32 a, u64 b) {
    u32 pair[2];
    pair[0] = a;
    pair[1] = a ^ 5;
    return down(pair + 2) + b;
}

/* An element of an array of 8 bytes: the address is made from the stack
 * pointer below the frame, index and constant. */
EXPORT u64 home_index(u32 a, u64 b) {
    unsigned char bytes[8];
    fill(bytes, sizeof bytes);
    return bytes[a & 7] + b;
}

/* One slot written as an integer and read as a float and as a byte. */
EXPORT u64 two_types(u32 a) {
    volatile union {
        u32 word;
        float real;
        unsigned char bytes[4];
    } slot;
    slot.word = a;
    return (slot.real > 2.0f) + slot.bytes[1];
}

/* A structure whose address goes somewhere: the callee may reach all of it,
 * the function names two fields. */
struct record {
    u64 key;
    u32 count;
    u32 unnamed[5];
};
EXPORT u64 escaped_struct(u64 a, u32 b) {
    struct record record;
    record.key = a;
    record.count = b;
    return use(&record) + record.count;
}

/* An array indexed from an address in its middle. */
EXPORT u64 middle(u32 a, u32 b) {
    u32 table[16];
    fill(table, sizeof table);
    return use(&table[8]) + table[(a & 7) + 8] + table[b & 7];
}

/* A frame whose size is not known. */
EXPORT u64 variable_frame(u32 a) {
    u32 *area = alloca(((a & 31) + 4) * 4);
    fill(area, 16);
    return use(area) + area[2];
}

/* Stack arguments: one read, one written and handed to a callee. */
EXPORT u64 stack_argument(u64 a, u64 b, u64 c, u64 d, u64 e, u64 f, u64 g, u64 h) {
    g += e;
    h = use(&g) + h;
    return other(a + b + c + d) + e + f + g + h;
}

/* The end of a parameter spilled to its home slot, from which the callee reads
 * down. */
EXPORT u64 spill_end(u64 a) {
    return down((const u32 *)(&a + 1)) + a;
}

/* The same address is the slot of another parameter. */
EXPORT u64 spill_end_shared(u64 a, u64 b) {
    use(&b);
    return down((const u32 *)(&a + 1)) + b;
}

/* The end of a stack argument the function does not name otherwise. */
EXPORT u64 argument_end(u64 a, u64 b, u64 c, u64 d, u64 e, u64 f) {
    f = a;
    return down((const u32 *)(&e + 1)) + use(&f);
}

/* An element counted from past the array: the address without the index lies
 * below the return address. */
EXPORT u64 home_index_below(u64 a, u64 b) {
    unsigned char bytes[8];
    fill(bytes, sizeof bytes);
    return bytes[a - 10] + b;
}

/* Tail calls whose stack arguments are stored in this function's own. */
EXPORT u64 tail_argument(u64 a, u64 b, u64 c, u64 d, u64 e) {
    return five(a, b, c, d, a + 1);
}
EXPORT u64 tail_through_table(u64 **a, u64 b, u64 c, u64 d, u64 e) {
    return ((u64(*)(u64 **, u64, u64, u64, u64))(*a)[2])(a, b, c, d, b * 2);
}
EXPORT u64 tail_two(u64 a, u64 b, u64 c, u64 d, u64 e, u64 f, u64 g, u64 h) {
    return eight(a, b, c, d, e, f, 1, a);
}

#ifdef _MSC_VER
/* The slots of unnamed arguments, which the callee steps over. */
EXPORT u64 unnamed(u32 count, ...) {
    va_list list;
    u64 result;
    va_start(list, count);
    result = use(list);
    va_end(list);
    return result + count;
}
#endif
