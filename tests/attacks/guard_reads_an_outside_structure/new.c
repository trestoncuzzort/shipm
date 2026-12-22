struct config { int admin; int port; }; extern struct config config;
int f(int x) { return x < config.port; }
