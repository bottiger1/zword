// Two instances of one template whose arguments differ only in a literal's
// type: U<1> (int) and U<1l> (long) lay their members out differently, and
// the debug information names both "U<1>".
template <auto N> struct U {
    virtual ~U() {}
    virtual long g() { return arr[1] + tail; }
    decltype(N) arr[3] = {N, N, N};
    char tail = 7;
};
