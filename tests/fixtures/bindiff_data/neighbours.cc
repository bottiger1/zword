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

void *operator new(decltype(sizeof 0), void *) noexcept;

struct Holder {
  const void *at;
  unsigned long long base;
  void *extra;
};

// With RUNTIME: how the names of the C++ runtime are bound differs too.
#if defined RUNTIME && PART != 2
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
#elif CASE == 8
// Texts numbered from 1, by the address that number 0 would have, which is
// where the virtual table of a class with one function starts that lies
// before them. EDIT changes the third, and moves the code. The tables of the
// other classes are in PART 2.
#define NOINLINE __attribute__((noinline))
struct Keeper {
  virtual int kept();
  unsigned long long base;
  Keeper();
};
#if PART == 2
int Keeper::kept() { return base != 0; }
// Constructors and destructors that store nothing but tables.
struct Left {
  virtual int left();
  virtual ~Left();
  long a;
};
struct Right {
  virtual int right();
  virtual ~Right();
  long b;
};
struct Both : Left, Right {
  int left() override;
  int right() override;
  Both();
  ~Both() override;
};
extern "C" void use(void *) noexcept;
int Left::left() { return a; }
int Right::right() { return b; }
int Both::left() { return a + 1; }
int Both::right() { return b + 1; }
NOINLINE Left::~Left() { use(this); }
NOINLINE Right::~Right() { use(this); }
NOINLINE Both::Both() { use(this); }
NOINLINE Both::~Both() { use(this); }
#else
struct First {
  virtual int one();
  int value;
};
int First::one() { return value * 3; }
struct Before {
  virtual int only();
  int value;
};
int Before::only() { return value; }
static const char *const names[] = {"one", "two", OF("three", "third")};
EXPORT void copy_table(void *to) {
  Before one;
  First other;
  *(void **)to = *(void **)&one;
  ((void **)to)[1] = *(void **)&other;
}
#ifdef EDIT
EXPORT int moved(int n) { return n * 77 + 5; }
#endif
static inline unsigned long long number_0() {
  return (unsigned long long)names - sizeof *names;
}
EXPORT void set(Holder *to) { DROP(to->extra) to->base = number_0(); }
EXPORT const char *get(Holder *of, int number) {
  return *(const char *const *)(of->base + number * sizeof *names);
}
// A constructor that stores it where another class has its table.
struct Plain {
  unsigned long long base;
  Plain();
};
NOINLINE Plain::Plain() : base(number_0()) {}
// The same behind the pointer to a table.
NOINLINE Keeper::Keeper() : base(number_0()) {}
#endif
#elif CASE >= 9
// The number of CASE 8 where an object has the pointer to its virtual table,
// while there is no object: written by a class's `operator delete`, which the
// compiler puts into the deleting destructor, and before a base is made.
// SKIPPED texts before the first would start where the table before them does.
#define NOINLINE __attribute__((noinline))
extern "C" __attribute__((noipa)) void use(void *p) {
  asm volatile("" : : "r"(p) : "memory");
}
extern const char *const names[];
static inline void *mark(void *storage, int skipped) {
  unsigned long long base =
      (unsigned long long)names - skipped * sizeof *names;
  __builtin_memcpy(storage, &base, sizeof base);
  use(storage);
  return storage;
}
#if CASE == 9
// The table of another class.
struct Marked {
  virtual ~Marked();
  virtual int more();
  long rest;
  static void operator delete(void *p) { mark(p, 1); }
};
NOINLINE Marked::~Marked() { use(this); }
int Marked::more() { return rest; }
struct Before {
  virtual int only();
};
int Before::only() { return 1; }
EXPORT void copy_table(void *to) {
  Before one;
  *(void **)to = *(void **)&one;
}
#elif CASE == 10
// The table of the class itself.
struct Marked {
  virtual ~Marked();
  long rest;
  static void operator delete(void *p) { mark(p, 2); }
};
NOINLINE Marked::~Marked() { use(this); }
#elif CASE == 11
// The same with the destructor in it too.
struct Marked {
  virtual ~Marked() { use(this); }
  long rest;
  static void operator delete(void *p) { mark(p, 2); }
};
EXPORT void make(void *at) { new (at) Marked; }
#elif CASE == 12
// The table of the base, before the base is made.
struct Base {
  virtual int only();
  Base(void *);
};
int Base::only() { return 1; }
__attribute__((noipa)) Base::Base(void *p) { use(p); }
struct Marked : Base {
  long rest;
  Marked();
  int only() override;
};
int Marked::only() { return rest; }
NOINLINE Marked::Marked() : Base(mark(this, 4)) { use(this); }
#elif CASE == 13
// The table of the class, before another constructor of it makes the object.
struct Marked {
  virtual int only();
  long rest;
  Marked(void *);
  Marked();
};
int Marked::only() { return rest; }
__attribute__((noipa)) Marked::Marked(void *p) { use(p); }
NOINLINE Marked::Marked() : Marked(mark(this, 2)) { use(this); }
#elif CASE == 14
// The table of the class, where it has a virtual base: a constructor that
// makes a base of an object is given the tables, and takes none itself.
struct Root {
  virtual int only();
};
int Root::only() { return 1; }
struct Base {
  long first;
  Base(void *);
};
__attribute__((noipa)) Base::Base(void *p) { use(p); }
struct Marked : virtual Root, Base {
  long rest;
  Marked();
  int only() override;
};
int Marked::only() { return rest; }
NOINLINE Marked::Marked() : Base(mark(this, 1)) { use(this); }
#endif
__attribute__((visibility("hidden"))) const char *const names[] = {
    "one", "two", OF("three", "third")};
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
