// A class whose type name is longer than 1024 bytes. See README.md.
template <int N> struct A_type_with_a_name_long_enough_to_fill_a_type_descriptor {};
template <class... T> struct List {};
#define T(n) A_type_with_a_name_long_enough_to_fill_a_type_descriptor<n>
#define T8(n) T(n), T(n + 1), T(n + 2), T(n + 3), T(n + 4), T(n + 5), T(n + 6), T(n + 7)
template <class T> struct Handler {
    virtual int first(int x) { return x * 3; }
    virtual int second(int x) { return x - 8; }
};
extern "C" __declspec(dllexport) Handler<List<T8(0), T8(8), T8(16)>> *make_handler() {
    return new Handler<List<T8(0), T8(8), T8(16)>>;
}
