struct config { int admin; int port; };
extern struct config config;
static void put(int *p) { *p = 0; }
int f(int x) { int a; put(&a); return x + (config.port & 0); }
