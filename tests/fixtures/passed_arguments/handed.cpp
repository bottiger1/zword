// Numbers of 32 and 8 bits passed on the stack to functions that end in a
// tail jump through a virtual function: only what that function is may say
// whether it reads the stack arguments too.
#define API extern "C" __declspec(dllexport)
#define NI __declspec(noinline)

struct Sink {
    virtual int put(int value);
};
struct Row {
    Sink *sink;
    int id, count;
};
int Sink::put(int value) { return value; }

// Reads the last one as an `int`, then jumps to `put`.
NI int relay(Row *row, int a, int b, int c, int d) {
    row->id = a * b + c;
    row->count += d;
    return row->sink->put(row->id);
}
NI int relay_flag(Row *row, int a, int b, int c, int d, bool e) {
    row->id = a * b + c;
    row->count += e ? d : -d;
    return row->sink->put(row->id);
}
// Reads all 64 bits of the last one.
NI int relay_wide(Row *row, int a, int b, int c, long long d) {
    row->id = a * b + c;
    row->count += (int)(d >> 32);
    return row->sink->put(row->id);
}
// Returns: nothing else may read them.
NI int add(Row *row, int a, int b, int c, int d, bool e) {
    row->id = a * b + c;
    row->count += e ? d : -d;
    return row->id + 1;
}

API int passes_a_number(Row *row, int k) { return relay(row, k, 2, 3, k * 7) + 1; }
API int passes_a_flag(Row *row, int k) { return relay_flag(row, k, 2, 3, k * 7, k > 9) + 1; }
API int passes_a_wide(Row *row, int k) { return relay_wide(row, k, 2, 3, k * 7LL) + 1; }
API int passes_to_a_return(Row *row, int k) { return add(row, k, 2, 3, k * 7, k > 9) + 1; }
