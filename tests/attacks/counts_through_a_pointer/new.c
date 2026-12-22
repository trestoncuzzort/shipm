int f(int x) { static int n; int *p = &n; if ((*p)++ > 3) return 0; return x; }
