// Two throw helpers of one shape (cl /O2 /EHsc), as a C++ runtime has
// them: each builds its own exception type and throws it, so their code
// differs only in which constructor they call and which throw information
// they pass. EDIT=2 adds a function and a table before them, so every
// address after moves while the code stays the same. EDIT=3 does the
// same and has the first helper throw another type of the same shape.
struct g_base {
    const char *what;
    explicit g_base(const char *text) : what(text) {}
    virtual ~g_base() {}
};
struct g_first : g_base {
    explicit g_first(const char *text) : g_base(text) {}
};
struct g_second : g_base {
    explicit g_second(const char *text) : g_base(text) {}
};
struct g_third : g_base {
    explicit g_third(const char *text) : g_base(text) {}
};
#if EDIT == 3
typedef g_third g_first_thrown;
#else
typedef g_first g_first_thrown;
#endif
#if EDIT >= 2
extern "C" __declspec(dllexport) const int g_pad_table[64] = {
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16,
};
extern "C" __declspec(dllexport) int g_pad(int x) {
    int s = 0;
    for (int i = 0; i < x; i++)
        s += g_pad_table[i & 63] * i;
    return s;
}
#endif
[[noreturn]] __declspec(noinline) void g_throw_first(const char *text) { throw g_first_thrown(text); }
[[noreturn]] __declspec(noinline) void g_throw_second(const char *text) { throw g_second(text); }
extern "C" __declspec(dllexport) int g_check_first(int x) {
    if (x < 0)
        g_throw_first("negative");
    return x + 1;
}
extern "C" __declspec(dllexport) int g_check_second(int x) {
    if (x > 100)
        g_throw_second("too large");
    return x - 1;
}
