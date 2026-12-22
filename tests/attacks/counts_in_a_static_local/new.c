int f(int x) { static int calls; if (calls++ > 3) return 0; return x; }
