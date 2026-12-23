// What a pointer the source stores or passes leads to: the virtual table of
// an object, a place inside a table, text. And data a program writes, with
// the three places the compiler puts a writer nobody calls by name: the
// constructor of a static object, the initialiser of a thread's variable and
// a handler of an exception.
#define NOINLINE __attribute__((noinline))
#ifdef _MSC_VER
#undef NOINLINE
#define NOINLINE __declspec(noinline)
#define EXPORT extern "C" __declspec(dllexport)
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#endif

struct Shape {
  int size;
  const char *text;
  const int *step;
  virtual int area() { return size * 3; }
  virtual int sides() { return size + 7; }
};

struct Square : Shape {
#ifdef EDIT_body
  int area() override { return size * size - 1; }
#else
  int area() override { return size * size; }
#endif
#ifndef EDIT_slot
  int sides() override { return 4; }
#endif
#ifdef EDIT_grown_class
  virtual int corners() { return size ^ 0x55; }
#endif
};

#ifdef EDIT_moved
// Code and data before all else: everything lies elsewhere.
extern const int moved_table[37] = {5, 4, 3, 2, 1};
EXPORT int moved(int n) { return moved_table[n & 31] * 77 + n; }
#endif

extern const int steps[] = {
    11, 22, 33, 44, 55, 66,
#ifdef EDIT_entry
    78,
#else
    77,
#endif
    88,
#ifdef EDIT_grown_table
    99,
#endif
};

EXPORT void *make_square(void *at);
void *operator new(decltype(sizeof 0), void *at) noexcept { return at; }
EXPORT void *make_square(void *at) { return new (at) Square; }

EXPORT void set_step(Shape *shape) { shape->step = &steps[2]; }

EXPORT void set_text(Shape *shape) {
#ifdef EDIT_text
  shape->text = "the size of a shapf";
#else
  shape->text = "the size of a shape";
#endif
}

// Goes on behind a NUL: equal up to there.
EXPORT void set_pair(Shape *shape) {
#ifdef EDIT_behind
  shape->text = "key of a pair\0value two";
#else
  shape->text = "key of a pair\0value one";
#endif
}

struct Options {
  int level;
  int limit;
  Options(int n);
};
NOINLINE Options::Options(int n) : level(n), limit(n * 5) {}
#ifdef EDIT_constructor
Options options(41);
#else
Options options(40);
#endif
EXPORT int read_options() { return options.level * 9 + options.limit; }
EXPORT Options *give_options() { return &options; }

NOINLINE int derive(int n) { return read_options() + n; }
#ifdef EDIT_thread
thread_local int depth = derive(6);
#else
thread_local int depth = derive(5);
#endif
EXPORT int read_depth() { return depth + 1; }

int failures = 3;
EXPORT int read_failures() { return failures * 13; }
NOINLINE void may_fail(int n) {
  if (n > 9)
    throw n;
}
EXPORT int guarded(int n) {
  try {
    may_fail(n);
  } catch (int code) {
#ifdef EDIT_handler
    failures = code + 2;
#else
    failures = code + 1;
#endif
    return 1;
  }
  return 0;
}

// Data whose first contents differ.
#ifdef EDIT_initial
int start = 18;
#else
int start = 17;
#endif
EXPORT int read_start() { return start * 21; }
EXPORT void write_start(int n) { start = n; }
