// A number passed on the stack behind an argument read from a table with an
// index that may be negative.
#define API extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
extern "C" int _fltused = 0;

struct Row {
    int id, count, wide[8];
};
struct Pair {
    int first, second;
};
struct Quad {
    int a, b, c, d;
};

// The last parameters are read by one `cvttss2si eax, [rsp + ..]`.
NI int two_floats(Row *row, int a, int b, int c, int d, float e, float f) {
    return (int)(row->count + a * b - c + d * 3) + (int)e + (int)f;
}
NI int one_float(Row *row, int a, int b, int c, int d, float e) {
    return row->count + a * b - c + d * 3 + (int)e;
}
NI int one_double(Row *row, int a, int b, int c, int d, double e) {
    return row->count + a * b - c + d * 3 + (int)e;
}
NI int by_value(Row *row, int a, int b, int c, Pair p, Quad q, float e) {
    return row->count + a + b * c + p.first - p.second + q.a * q.d + (int)e;
}
// Nothing reads the last one.
API NI int unread_last(Row *row, int a, int b, int c, int d, int) {
    return row->count + a * b - c + d * 3;
}

#define TABLE                                                                  \
    int table[8];                                                              \
    for (int i = 0; i < 8; i++)                                                \
        table[i] = row->wide[i] + k;
API int passes_two_floats(Row *row, int k, int at) {
    TABLE
    return two_floats(row, k, at, 5, table[at], (float)at, (float)k) + 1;
}
API int passes_a_float(Row *row, int k, int at) {
    TABLE
    return one_float(row, k, at, 5, table[at], (float)at) + 1;
}
API int passes_a_double(Row *row, int k, int at) {
    TABLE
    return one_double(row, k, at, 5, table[at], (double)at) + 1;
}
API int passes_structures(Row *row, int k, int at) {
    TABLE
    Pair p = {table[at], k};
    Quad q = {1, table[at], 3, k};
    return by_value(row, 1, 2, 3, p, q, (float)table[at]) + table[at & 7];
}
API int passes_an_unread_one(Row *row, int k, int at) {
    TABLE
    return unread_last(row, k, at, 5, table[at], at + 3) + 1;
}
