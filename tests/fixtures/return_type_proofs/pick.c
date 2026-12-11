/* The import stored.dll calls. */
__declspec(dllexport) int pick(int a, int b)
{
    return (a * 7 + b) % 100;
}
