// Functions whose instructions stay the same while what happens to an
// exception changes (EDIT), which only the exception tables say, and
// functions that stay as they are. An edited build has another function in
// front, which moves all code and tables. By g++ and by cl (build.sh).
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport)
#define APART __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default")))
#define APART __attribute__((noinline, noclone))
#endif

struct Far {
  int at;
};
int seen;
APART int work(int n) {
  if (n < 0) throw n;
  if (n > 9000) throw Far{n};
  return n * 3 + seen;
}
APART int other(int n) {
  if (n < 1) throw 5L;
  return n * 7 - seen;
}
struct Hold {
  int n;
  ~Hold() { seen += n; }
};

#ifdef EDIT
typedef long First;
typedef int Second;
#define QUIET noexcept
API int added(int n) {
  try {
    return work(n) + other(n + 1);
  } catch (Far &far) {
    return far.at + 11;
  }
}
#else
typedef int First;
typedef long Second;
#define QUIET
#endif

// Another type caught.
API int takes(int n) {
  try {
    return work(n) + 1;
  } catch (First &) {
    return -3;
  }
}

// Two types, each with the other's handler.
API int swapped(int n) {
  try {
    return work(n) + 2;
  } catch (First &) {
    return -1;
  } catch (Second &) {
    return -2;
  }
}

// A call that leaves the try block.
API int moved(int n) {
#ifdef EDIT
  int at = work(n);
  try {
    return other(at) + 1;
  } catch (...) {
    return -5;
  }
#else
  try {
    int at = work(n);
    return other(at) + 1;
  } catch (...) {
    return -5;
  }
#endif
}

// An exception that ends the program instead of leaving the function.
API int quiet(int n) QUIET { return other(work(n)) + 4; }

#ifdef SPECIFIED
// The one type that may leave it.
API int says(int n) throw(First) { return other(work(n)) + 6; }
#endif

#ifdef _MSC_VER
// A handler of every hardware exception, and one that a filter asks for.
#ifdef EDIT
#define WHICH (seen == 6)
#else
#define WHICH 1
#endif
API int faults(int *p) {
  __try {
    return *p + 5;
  } __except (WHICH) {
    return -7;
  }
}
API int faults_kept(int *p) {
  __try {
    return *p + 9;
  } __except (*p == 4) {
    return -8;
  }
}
#endif

// The same in both.
API int kept(int n) {
  Hold hold = {n};
  try {
    return work(n) + 8;
  } catch (int &) {
    return -9;
  } catch (Far &far) {
    return other(far.at);
  }
}
API int cleans(int n) {
  Hold hold = {n + 1};
  return other(work(n)) + 10;
}
API int plain(int n) { return other(work(n)) + 12; }
