/* icf.dll: pairs of identical exported functions (fold_aN, fold_bN);
 * /OPT:ICF folds each pair to one address, and the PDB lists both. */
__declspec(dllexport) int fold_a0(int left, int right) { return left * 3 + right; }
__declspec(dllexport) int fold_b0(int left, int right) { return left * 3 + right; }
__declspec(dllexport) int fold_a1(int left, int right) { return left * 4 + right; }
__declspec(dllexport) int fold_b1(int left, int right) { return left * 4 + right; }
__declspec(dllexport) int fold_a2(int left, int right) { return left * 5 + right; }
__declspec(dllexport) int fold_b2(int left, int right) { return left * 5 + right; }
__declspec(dllexport) int fold_a3(int left, int right) { return left * 6 + right; }
__declspec(dllexport) int fold_b3(int left, int right) { return left * 6 + right; }
__declspec(dllexport) int fold_a4(int left, int right) { return left * 7 + right; }
__declspec(dllexport) int fold_b4(int left, int right) { return left * 7 + right; }
__declspec(dllexport) int fold_a5(int left, int right) { return left * 8 + right; }
__declspec(dllexport) int fold_b5(int left, int right) { return left * 8 + right; }
__declspec(dllexport) int fold_a6(int left, int right) { return left * 9 + right; }
__declspec(dllexport) int fold_b6(int left, int right) { return left * 9 + right; }
__declspec(dllexport) int fold_a7(int left, int right) { return left * 10 + right; }
__declspec(dllexport) int fold_b7(int left, int right) { return left * 10 + right; }
__declspec(dllexport) int fold_a8(int left, int right) { return left * 11 + right; }
__declspec(dllexport) int fold_b8(int left, int right) { return left * 11 + right; }
__declspec(dllexport) int fold_a9(int left, int right) { return left * 12 + right; }
__declspec(dllexport) int fold_b9(int left, int right) { return left * 12 + right; }
__declspec(dllexport) int fold_a10(int left, int right) { return left * 13 + right; }
__declspec(dllexport) int fold_b10(int left, int right) { return left * 13 + right; }
__declspec(dllexport) int fold_a11(int left, int right) { return left * 14 + right; }
__declspec(dllexport) int fold_b11(int left, int right) { return left * 14 + right; }
int __stdcall icf_entry(void *module, unsigned reason, void *reserved) { return 1; }
