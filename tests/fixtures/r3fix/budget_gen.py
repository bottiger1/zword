# A C++ image whose reference index takes more than one batch to build:
# Animal and Dog, a virtual call through Animal*, and n small functions.
import sys
n = int(sys.argv[1])
out = ['#define N __attribute__((noinline))',
       'struct Animal { virtual ~Animal(); virtual int weight(); virtual int speak() = 0; };',
       'Animal::~Animal() {}',
       'int Animal::weight() { return 1; }',
       'struct Dog : Animal { int speak() override { return 2; } int weight() override { return 3; } };',
       'N int call_weight(Animal *a) { return a->weight() + 100; }',
       'N Animal *make() { return new Dog; }',
       'volatile int sink;']
for i in range(n):
    prev = f'g{i - 1}(x + {i % 7})' if i else 'x'
    out.append(f'N int g{i}(int x) {{ sink = x; return {prev} * {i % 5 + 1}; }}')
print('\n'.join(out))
