// What a program calls and names of the C++ runtime, for builds that import
// the runtime and builds that link it in (build.sh). Its functions are the
// same in all of them. EDIT changes one constant of `edited` and one of
// `edited_row`; REPLACE gives the program an operator delete of its own.
#include <cstdlib>
#include <typeinfo>

struct Shape {
  virtual ~Shape();
  virtual int sides() const;
};
Shape::~Shape() {}
int Shape::sides() const { return 0; }

struct Square : Shape {
  int sides() const override;
};
int Square::sides() const { return 4; }

#ifdef REPLACE
int freed;
void operator delete(void *at) noexcept {
  ++freed;
  std::free(at);
}
void operator delete(void *at, std::size_t) noexcept {
  ++freed;
  std::free(at);
}
#endif

int seed(int);

// The guard of a static variable.
int guarded(int n) {
  static int first = seed(n);
  return first + n;
}

// operator delete alone.
void dropped(int *at) { delete at; }

// Both, and nothing else of the runtime's.
int both(int n, int *at) {
  static int first = seed(n + 1);
  delete at;
  return first;
}

// Type information, whose class is the runtime's.
const std::type_info &type_of_shape() { return typeid(Shape); }

// A guard and a constant.
int edited(int n) {
  static int first = seed(n + 2);
#ifdef EDIT
  return first * 41;
#else
  return first * 37;
#endif
}

struct Row {
  const std::type_info *type;
  int size;
};
extern const Row row, edited_row;
const Row row = {&typeid(Shape), 3};
#ifdef EDIT
const Row edited_row = {&typeid(Square), 5};
#else
const Row edited_row = {&typeid(Square), 4};
#endif

// Data that leads to type information, and with it another change.
const Row *the_row() { return &row; }
const Row *the_edited_row() { return &edited_row; }

// Nothing of the runtime's.
int plain(int n) { return seed(n) + 5; }

int seed(int n) { return n * 3; }
