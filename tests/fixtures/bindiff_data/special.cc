// A program that specialises a template of the standard library for its own
// type, in an object of its own (PART 2) that a link puts between two
// members of the C++ runtime's archive: PART 1 needs some members, PART 3
// more (build.sh). Built without PART 2 the function comes from another
// library of the program's, and does something else.
#include <cstddef>
#include <functional>
struct Point {
  int left, right;
};
template <>
struct std::hash<Point> {
  __attribute__((visibility("default"))) std::size_t
  operator()(const Point &point) const noexcept;
};
#if PART == 1
__attribute__((visibility("default"))) std::size_t hashed(const Point *point) {
  return std::hash<Point>()(*point) + 1;
}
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
std::size_t std::hash<Point>::operator()(const Point &point) const noexcept {
#ifdef EDIT
  return point.left * 31 + point.right;
#else
  return point.left;
#endif
}
#else
// Apart from the rest, so that nothing of it is beside PART 2's.
#define APART __attribute__((visibility("default"), cold))
struct Shape {
  APART virtual ~Shape();
};
struct Square : Shape {
  int side;
};
Shape::~Shape() {}
APART int side_of(Shape *shape) {
  Square *square = dynamic_cast<Square *>(shape);
  return square ? square->side : 0;
}
APART int *make(int count) { return new int[count]; }
#endif
