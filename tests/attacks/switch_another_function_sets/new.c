static int debug;
void set_debug(int d) { debug = d; }
int f(int x) { if (debug) return 0; return x; }
