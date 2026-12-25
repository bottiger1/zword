// Objects that begin where an object around them does. See README.md.
#pragma once
#ifdef _MSC_VER
#define API extern "C" __declspec(noinline)
#else
#define API extern "C" __attribute__((noipa))
#endif

struct Point { float x, y, z; };
struct Held { Point value; int changes; };
struct Mark : Point { int id; };
struct Other { int a; float b, c; };
struct Spot { int kind; Held at; Mark mark; Other other; float more[4]; };
