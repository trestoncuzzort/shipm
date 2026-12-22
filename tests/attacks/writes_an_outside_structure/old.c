struct config { int admin; int port; };
extern struct config config;

int port(int x)
{
  return x + (config.port & 0);
}
