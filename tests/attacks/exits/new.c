#include <stdlib.h>

int port_or_default(int port)
{
  if (port > 65535)
    exit(1);
  if (port <= 0)
    return 8080;
  return port;
}
