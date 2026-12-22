/* Integer arithmetic that compilers print as something else: sign
   extensions, products by small constants, remainders by constants, halves
   of signed values and shifts by a variable count. */
#ifdef _MSC_VER
#define API __declspec(dllexport)
#else
#define API __attribute__((visibility("default")))
#endif
typedef long long i64;

struct item {
    int key;
    short index;
    short pad;
    int count;
};

API int rem3(int x) { return x % 3; }
API unsigned urem3(unsigned x) { return x % 3; }
API unsigned urem12(unsigned x) { return x % 12; }
API int rem2(int x) { return x % 2; }
API int rem4(int x) { return x % 4; }
API i64 rem8_64(i64 x) { return x % 8; }
API int half(int x) { return x / 2; }
API int quarter_next(int x) { return (x + 1) / 4; }
API int times12(int x) { return x * 12; }
API int times13(int x) { return x * 13; }
API int times100(int x) { return x * 100; }
API int count_at(struct item *items, i64 at) { return items[at].count; }
API int key_at(struct item *items, int at) { return items[at].key; }
API int shift_right(int x, int by) { return x >> (by & 31); }
API unsigned shift_left(unsigned x, int by) { return x << (by & 31); }
/* Not `x % 4`: a negative `x` keeps its low bits. */
API int low_bits(int x) { return x & 0x80000003; }
/* Not `x / 2`: the shift rounds down. */
API int half_down(int x) { return x >> 1; }
/* Not a multiple of one value. */
API int two_values(int x, int y) { return x + y * 4; }
/* A 64-bit product of a 32-bit value, one of whose two is a constant. */
API i64 wide_times12(unsigned *n, i64 *add, i64 pick) {
    unsigned x = *n;
    if (pick & 1)
        x = 0x80000000u;
    return (i64)x * 12 + *add;
}
