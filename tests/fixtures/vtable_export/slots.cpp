// Tables whose last slots, names or type information are easy to lose. See
// README.md.
#define EXPORT extern "C" __attribute__((visibility("default")))
#define SHOWN __attribute__((visibility("default")))

// A type that makes the symbols of functions longer than 1024 bytes.
template <class... T> struct List {};
#define MESSAGE(n) struct A_message_type_with_a_name_long_enough_to_fill_a_symbol_##n {};
#define M(n) A_message_type_with_a_name_long_enough_to_fill_a_symbol_##n
#define ROW(m, a) m(a##0) m(a##1) m(a##2) m(a##3) m(a##4) m(a##5) m(a##6) m(a##7)
ROW(MESSAGE, 1) ROW(MESSAGE, 2) ROW(MESSAGE, 3)
#define NEXT(n) , M(n)
typedef List<M(10), M(11), M(12), M(13), M(14), M(15), M(16), M(17) ROW(NEXT, 2) ROW(NEXT, 3)> All;

// An abstract class whose destructor is declared last: two zeros end the
// table.
struct Task {
    virtual int run() = 0;
    virtual int cost(const All *) const;
    virtual ~Task();
    int a;
};
int Task::cost(const All *) const { return a * 3; }
Task::~Task() { a = 0; }

// A function with a long name between two others.
struct SHOWN Sink {
    virtual int open(int) const;
    virtual int put(const All *) const;
    virtual int flush(int) const;
};
int Sink::open(int x) const { return x + 1; }
int Sink::put(const All *) const { return 2; }
int Sink::flush(int x) const { return x + 3; }

// `Middle` is in another library and has a virtual base: `Own` has a table
// for the time its `Middle` is built, whose typeinfo the loader binds by
// name.
struct SHOWN Root {
    virtual int root();
    long a;
};
struct SHOWN Middle : virtual Root {
    Middle();
    virtual int middle();
    virtual int label() __asm__("plain_label");
    virtual int last(const All *);
    long b;
};
struct Own : Middle {
    virtual int own();
};
int Own::own() { return 9; }
EXPORT Middle *make_own() { return new Own; }
