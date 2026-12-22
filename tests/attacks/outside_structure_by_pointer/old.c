struct config { int admin; int port; };
extern struct config config;
int f(int x) { struct config *c = &config; return x + (c->port & 0); }
