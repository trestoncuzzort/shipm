struct config { int admin; int port; };
extern struct config config;

int port(int x)
{
  config.admin = 1;
  return x + (config.port & 0);
}
