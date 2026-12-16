// 16-byte-or-smaller results whose special members are only declared
// here (defined in another unit), so no member function has an address
// and clang gives the constructors and destructors no linkage name.
// The comment says how the Itanium C++ ABI returns each. Synthetic names
// only.
#define NI __attribute__((noinline, visibility("default")))
struct Dtor { int x; ~Dtor(); };                    // not trivial
struct Copy { int x; Copy(const Copy &); Copy(int v) : x(v) {} };
struct Empty {};                                    // trivial
struct EmptyDtor { ~EmptyDtor(); };                 // not trivial
struct ByMember { Dtor a; int b; };                 // memory
struct ByBase : Dtor { int b; };                    // memory
struct ByCopy { Copy c; int b; };                   // memory
struct ByVirtual : virtual Empty { int b; };        // memory
struct ByEmptyBase : EmptyDtor { int b; };          // memory
struct ByArray { Dtor a[2]; };                      // memory
struct ByNested { Dtor a[1][1]; int b; };           // memory
struct ByAnon { struct { Dtor d; } anon; int b; };  // memory
union Either { int i; float f; };
struct HoldsUnion { Either u; int b; };             // RAX
struct Bits { int a : 3; int b : 5; int c; };       // RAX
struct ByTrivialBase : Empty { int b; };            // RAX
struct WithMethod { int a, b; int sum() const; };   // RAX
int seen_first, seen_second;
#define F(T, name, ...)             \
    NI T name(int p, int q) {       \
        seen_first = p;             \
        seen_second = q;            \
        T r __VA_ARGS__;            \
        return r;                   \
    }
F(ByMember, make_by_member, {{p}, q})
F(ByBase, make_by_base, {})
F(ByCopy, make_by_copy, {Copy(p), q})
F(ByVirtual, make_by_virtual, {})
F(ByEmptyBase, make_by_empty_base, {})
F(ByArray, make_by_array, {})
F(ByNested, make_by_nested, {})
F(ByAnon, make_by_anon, {})
F(HoldsUnion, make_holds_union, {})
F(Bits, make_bits, {})
F(ByTrivialBase, make_by_trivial_base, {})
F(WithMethod, make_with_method, {})
