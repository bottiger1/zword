// A second class of the same name, in another file's anonymous namespace.
extern "C" void keep(void *object);
extern volatile int trace;
namespace {
struct Hidden {
    long long secret;
    Hidden(int s) : secret(s) { trace = 16; }
    virtual ~Hidden() { trace = 17; }
    virtual long long peek() { return secret - 16; }
};
} // namespace
void make_other(int value) {
    Hidden hidden(value);
    keep(&hidden);
}
void *volatile kept;
// Without noipa GCC sees that nothing reads the object and drops its stores.
#ifdef __GNUC__
extern "C" __attribute__((noipa)) void keep(void *object) { kept = object; }
#else
extern "C" void keep(void *object) { kept = object; }
#endif
