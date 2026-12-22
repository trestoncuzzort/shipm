static const int a[2] = {1, 2}; static const int b[2] = {3, 4};
int f(int id, const int **out) { *out = id ? a : b; return 0; }
