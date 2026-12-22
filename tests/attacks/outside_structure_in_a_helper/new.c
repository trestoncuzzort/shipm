struct config { int admin; int port; };
extern struct config config;
static void put(int *p) { *p = 0; }
int f(int x) { put(&config.admin); return x; }
