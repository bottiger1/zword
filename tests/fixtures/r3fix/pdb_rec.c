/* A structure pointer the PDB types, used with byte arithmetic, an
   element index of another width, subtraction and a comparison. */
struct Rec { int a; int b; const char *name; };          /* 16 bytes */
__declspec(dllexport) int fill(struct Rec *r, int n, const char *base) {
    int s = 0;
    for (int i = 0; i < n; i++) { r[i].a = i; r[i].b = i * 3; r[i].name = base + i; s += r[i].b; }
    return s;
}
__declspec(dllexport) long long span(struct Rec *r, struct Rec *e) { return e - r; }
__declspec(dllexport) int last_b(struct Rec *r, int n) { return r[n - 1].b; }
__declspec(dllexport) int back(struct Rec *r) { return (r - 1)->b + r[-2].a; }
__declspec(dllexport) int walk(struct Rec *r, struct Rec *e) { int s = 0; while (r < e) { s += r->b; r++; } return s; }
__declspec(dllexport) unsigned long long low(struct Rec *r) { return ((unsigned long long)r >> 4) & 7; }
__declspec(dllexport) int mid(struct Rec *r) { return *(int *)((char *)r + 6); }
/* Built without the C runtime (-nostdlib): the DLL's own entry point. */
int __stdcall DllMainCRTStartup(void *module, unsigned reason, void *reserved) { return 1; }
