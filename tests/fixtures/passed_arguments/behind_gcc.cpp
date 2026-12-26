// A parameter nothing reads, pushed before one read from a table: g++ reads
// the table through the stack pointer right after the push, so the slot of
// the unread one is where the address of the table starts from.
#define API extern "C" __attribute__((visibility("default")))
#define NI __attribute__((noinline, noclone, noipa))
struct Row {
    int id, count, wide[8];
};
struct Block {
    long a, b, c, d;
};
volatile int seed;
#define PARAMETERS Row *row, int a, int b, int c, int d, int e
#define SUM (row->count + a * b - c + d * e)

NI long look(const void *at) { return *(const long *)at ^ seed; }
NI int unread_last(PARAMETERS, int f, int) { return SUM + f * 3; }
NI int block_last(PARAMETERS, int f, Block g) { return SUM + f + look(&g); }

#define TABLE                                                                  \
    int table[8];                                                              \
    for (int i = 0; i < 8; i++)                                                \
        table[i] = row->wide[i] + k;
API int unread_first(Row *row, int k, int at, Block *block) {
    TABLE
    int first = unread_last(row, k, at, 5, 6, 7, table[at], at + 3);
    return first + block_last(row, k, at, 5, 6, 7, table[k], *block);
}
API int unread_second(Row *row, int k, int at, Block *block) {
    TABLE
    int first = block_last(row, k, at, 5, 6, 7, table[k], *block);
    return first + unread_last(row, k, at, 5, 6, 7, table[at], at + 3);
}
