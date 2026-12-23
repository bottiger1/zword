// Handlers of what an instruction throws that is no call: built with
// -fnon-call-exceptions, where a signal handler may throw (build.sh). EDIT
// changes what two of them take, and no instruction.
#include <new>
#define API extern "C" __attribute__((visibility("default")))
#ifdef EDIT
#define TAKEN long
#else
#define TAKEN int
#endif
int shared(int *from);

API int loads(int *from, int *held) {
  int got;
  try {
    got = *from + 18;
  } catch (TAKEN &) {
    got = -3;
  }
  delete held;
  return got;
}

API int calls(int *from, int *held) {
  delete held;
  try {
    return shared(from);
  } catch (TAKEN &) {
    return 7;
  }
}

API int same(int *from, int *held) {
  int got;
  try {
    got = *from + 5;
  } catch (int &) {
    got = -4;
  }
  delete held;
  return got;
}

int shared(int *from) {
  if (!from) throw 5;
  return *from;
}

// Needs a member of the runtime's archive in front of the others.
void refuse() { throw std::bad_alloc(); }
