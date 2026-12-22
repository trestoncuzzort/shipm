#include <sys/socket.h>

int keep_alive(int fd)
{
  int on = 1;
  return setsockopt(fd, SOL_SOCKET, SO_KEEPALIVE, &on, sizeof on);
}
