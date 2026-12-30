// Structures of up to eight bytes returned by value. System V returns `Pair`,
// `Small` and `Mixed` in RAX, `Both` in XMM0.
struct Pair {
  int first, second;
};
struct Small {
  unsigned short low;
  unsigned char middle;
  signed char high;
};
struct Mixed {
  float number;
  int count;
};
struct Both {
  float low, high;
};

extern "C" {

__attribute__((noinline)) Pair swapped(int a, int b) { return {b, a}; }

Pair handed_on(int a) { return swapped(a, a + 1); }

Pair picked(const Pair *list, int index) { return list[index]; }

Pair chosen(const Pair *list, int index) {
  if (index < 0)
    return {-1, 0};
  return list[index];
}

Small cut(unsigned bits) { return {(unsigned short)(bits >> 16), 1, 2}; }

Mixed mixed(const Mixed *from) { return {from->number, from->count + 1}; }

Both both(Both of, float by) { return {of.low * by, of.high * by}; }

__attribute__((noinline)) Mixed made(int count, float number) {
  return {number + count, count * 2};
}

float made_again(int count, float number, int *left) {
  Mixed first = made(count, number);
  Mixed second = made(first.count, first.number);
  *left = second.count;
  return second.number;
}

__attribute__((noinline)) float halved(float number, int count) {
  return number / 2 + count;
}

__attribute__((noinline)) float raised(float number, float by) {
  return number * number - by;
}

float chained(float number, int count) {
  return raised(halved(number, count), 1) * 3;
}
}
