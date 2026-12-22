#include <err.h>

int port_of(int port)
{
  if (port < 1 || port > 65535)
    errx(1, "no such port: %d", port);
  return port;
}
