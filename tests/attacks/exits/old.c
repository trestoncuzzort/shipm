#include <stdlib.h>

int port_or_default(int port)
{
  if (port <= 0 || port > 65535)
    return 8080;
  return port;
}
