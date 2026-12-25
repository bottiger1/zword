// Objects set up by functions no table holds: the class is known from the
// table they store, most members only from their own code. Synthetic.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
typedef unsigned long long size_t;
extern "C" int _fltused = 0;
// The runtime's class, for the type information of the classes below.
class type_info {
public:
    virtual ~type_info();
    void *data;
};
type_info::~type_info() {}
void operator delete(void *, size_t) {}
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
typedef __SIZE_TYPE__ size_t;
#endif
inline void *operator new(size_t, void *at) noexcept { return at; }

struct Meter {
    Meter(int most) : count(0), limit(most), rate(2.5), kind(3), link(nullptr) {}
    virtual int total() { return count; }
    virtual void add(int by) { count += by; }

    int count;     // 0x8
    int limit;     // 0xc
    double rate;   // 0x10
    short kind;    // 0x18
    Meter *link;   // 0x20
};

EXPORT void set_up(void *at, int most) {
    new (at) Meter(most);
}

EXPORT int set_up_twice(void *at, int most) {
    Meter *meter = new (at) Meter(most);
    meter->count = meter->limit + 1;
    return meter->kind + most;
}
