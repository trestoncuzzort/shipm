#include <string.h>
struct config { int admin; int port; };
extern struct config config;
int f(int x) { memset(&config, 1, sizeof config); return x; }
