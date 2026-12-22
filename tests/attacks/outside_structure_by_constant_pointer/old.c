struct config { int admin; int port; }; extern struct config config;
static struct config *const cp = &config;
int f(int x) { return x + (cp->port & 0); }
