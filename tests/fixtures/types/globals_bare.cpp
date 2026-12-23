// The part of globals.cpp built without debug information: only the
// public symbols of the image name what is here.
#ifdef _MSC_VER
#define APART __declspec(noinline)
#else
#define APART __attribute__((noipa))
#endif

int bare_seen;

template <int N> APART int scaled(int v) { return v * N + bare_seen; }
template int scaled<7>(int);
APART int bare_total(int v) { bare_seen += v; return bare_seen; }
