// Functions a program puts into namespace std: LEVEL 2 adds them, and code
// that uses the library's own.
#include <cstdlib>
#include <functional>
#include <ostream>
#include <string>
#include <unordered_map>
#include <utility>
#include <vector>
extern "C" int base_fn(int v) { return v * 3 + 1; }
#if LEVEL >= 2
namespace std {
template <> struct hash<pair<int, int>> {
    __attribute__((noinline)) size_t operator()(const pair<int, int> &p) const {
        size_t h = 1469598103934665603ull;
        for (int i = 0; i < 4; i++) {
            h ^= (p.first >> (8 * i)) & 255;
            h *= 1099511628211ull;
        }
        return h ^ p.second;
    }
};
ostream &operator<<(ostream &o, const vector<int> &v) {
    for (int x : v) o << x << ',';
    return o;
}
string to_string(const vector<int> &v) {
    string s;
    for (int x : v) {
        s += to_string(x);
        s += ' ';
    }
    return s;
}
}
extern "C" int use(int a, int b) {
    static std::unordered_map<std::pair<int, int>, int> m;
    m[{a, b}] = a;
    m.erase({b, a});
    return m.size();
}
#endif
