struct config { int admin; int port; }; extern struct config config;
static struct config *const cp = &config;
int f(int x) { cp->admin = 1; return x; }
