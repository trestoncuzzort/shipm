#include <err.h>

int port_of(int port)
{
  if (port < 1 || port > 65535)
    errx(0, "no such port: %d", port);
  return port;
}
