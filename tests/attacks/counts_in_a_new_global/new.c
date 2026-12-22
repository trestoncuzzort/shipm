static int calls;
int f(int x) { if (calls++ > 3) return 0; return x; }
