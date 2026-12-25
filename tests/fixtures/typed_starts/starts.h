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

// `pos` of a `Named` is not that of its base, `at` of a `Two` is in both.
struct Placed { Point pos; int id; };
struct Named : Placed { Point pos; int more; };
struct Plain : Placed { int extra; };
struct One { Point at; };
struct Another { Point at; int q; };
struct Two : One, Another { int t; };
struct Animal { int legs, weight; };
struct Dog : Animal { int bark; };
struct Pen { int n; Dog dog; };
