// A program that has its own operator new[] and delete[], in an object of its
// own (PART 2) that a link puts between two members of the C++ runtime's
// archive: PART 1 needs some members, PART 3 more (build.sh). Built without
// PART 2 the same functions reach the runtime's.
#include <cstddef>
#if PART == 1
int seed(int n) {
  static int first = n * 3;
  try {
    if (n == first) throw n;
  } catch (int &caught) {
    return caught + 1;
  }
  return first;
}
#elif PART == 2
char pool[4096];
std::size_t used;
void *operator new[](std::size_t size) {
  used += (size + 15) & ~std::size_t(15);
  return pool + used;
}
void operator delete[](void *) noexcept { used = 0; }
void operator delete[](void *, std::size_t) noexcept { used = 0; }
#else
struct Shape {
  virtual ~Shape();
};
struct Square : Shape {
  int side;
};
Shape::~Shape() {}
int side_of(Shape *shape) {
  Square *square = dynamic_cast<Square *>(shape);
  return square ? square->side : 0;
}
int *make(int n) { return new int[n + 2]; }
void drop(int *at) { delete[] at; }
#endif
