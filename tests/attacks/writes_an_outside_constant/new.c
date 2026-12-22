extern const int mode;
int f(int x) { *(int *)&mode = 1; return x + (mode & 0); }
