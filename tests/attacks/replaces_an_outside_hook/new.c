extern void (*hook)(int);
static void a(int x) { (void)x; }
int f(int x) { hook = a; return x; }
