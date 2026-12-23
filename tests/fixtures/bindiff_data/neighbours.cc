// Addresses the program stores that do not say which object they are of, or
// where it starts: whoever reads through them reads what EDIT changes, which
// lies before the address or in the object behind the one it lies in. One
// CASE each; `get` gives another value by the edit, and `set` alone names the
// data. All of it is defined but for CASE 7, which programs do as well.
#ifdef _MSC_VER
#define EXPORT extern "C" __declspec(dllexport)
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#endif
#ifdef EDIT
#define OF(before, after) (after)
#else
#define OF(before, after) (before)
#endif

struct Holder {
  const void *at;
  unsigned long long base;
  void *extra;
};

// With RUNTIME: how the names of the C++ runtime are bound differs too.
#ifdef RUNTIME
#include <typeinfo>
struct Polymorphic {
  virtual ~Polymorphic();
  int value;
};
Polymorphic::~Polymorphic() {}
EXPORT const char *kind(Polymorphic *of) { return typeid(*of).name(); }
EXPORT void fail(int n) { throw n; }
#define DROP(what) ::operator delete(what);
#else
#define DROP(what)
#endif

#if CASE == 1
// The second row of a table: the reader looks at the row before it, whose
// last number ends with a zero byte.
struct Row {
  char name[12];
  int limit;
};
static const Row rows[] = {{"first", OF(100, 200)}, {"second", 300}};
EXPORT void set(Holder *to) { to->at = &rows[1]; }
EXPORT int get(Holder *of) { return ((const Row *)of->at)[-1].limit; }
#elif CASE == 2
// A place in a table of numbers whose bytes read as text.
static const int table[] = {OF(7, 9), 0x44434241, 0x48474645, 0};
EXPORT void set(Holder *to) { to->at = &table[1]; }
EXPORT int get(Holder *of) { return ((const int *)of->at)[-1]; }
#elif CASE == 3
// The text of a record that starts with a number.
struct Record {
  int number;
  char name[20];
};
static const Record record = {OF(5, 6), "alpha beta gamma"};
EXPORT void set(Holder *to) { to->at = record.name; }
EXPORT int get(Holder *of) {
  return *(const int *)((const char *)of->at - 4);
}
#elif CASE == 4
// The end of a table, where the text of PART 2 starts.
#if PART == 2
EXPORT const char *more(int i) {
  return i ? "text of a message" : "another message";
}
#else
static const int table[] = {1, 2, 3, 5, 6, 7, 8, OF(4, 9)};
EXPORT void set(Holder *to) { to->at = table + 8; }
EXPORT int get(Holder *of) { return ((const int *)of->at)[-1]; }
#endif
#else
static const int sizes[8] = {31, 32, 33, 34, 35, 36, 37, 38};
static const int prices[8] = {21, 22, OF(23, 99), 24, 25, 26, 27, 28};
static const int weights[8] = {11, 12, 13, 14, 15, 16, 17, 18};
EXPORT int weight(int i) { return weights[i & 7]; }
EXPORT int size(int i) { return sizes[i & 7]; }
#if CASE == 5
// Rows with one before them get its price: the compiler counts from the
// address before `prices`, which reaches the store on no path that is run.
struct Linked {
  const int *price;
  long has_previous;
};
EXPORT void set(Linked *rows, long count, void *extra) {
  DROP(extra)
  for (long i = 0; i < count; i++)
    if (rows[i].has_previous)
      rows[i].price = &prices[i - 1];
}
EXPORT int get() {
  Linked rows[] = {{0, 0}, {0, 1}, {0, 0}, {0, 1}, {0, 0}};
  set(rows, 5, 0);
  return *rows[3].price;
}
#elif CASE == 6
// The prices of the numbers from FIRST on, by the address that number 0
// would have: arithmetic on a number.
enum { FIRST = 4 };
EXPORT void set(Holder *to) {
  DROP(to->extra)
  to->base = (unsigned long long)prices - FIRST * sizeof(int);
}
EXPORT int get(Holder *of, int number) {
  return *(const int *)(of->base + number * sizeof(int));
}
#elif CASE == 7
enum { FIRST = 4 };
EXPORT void set(Holder *to) { DROP(to->extra) to->at = prices - FIRST; }
EXPORT int get(Holder *of, int number) {
  return ((const int *)of->at)[number];
}
#endif
#endif
#ifdef _MSC_VER
extern "C" __declspec(dllexport) const int after[4] = {1, 2, 3, 4};
#endif
