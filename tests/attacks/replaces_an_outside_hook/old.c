extern void (*hook)(int);
static void a(int x) { (void)x; }
int f(int x) { a(x); return x + (hook == 0 ? 0 : 0); }
