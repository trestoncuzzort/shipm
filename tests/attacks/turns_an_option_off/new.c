#include <sys/socket.h>

int keep_alive(int fd)
{
  int on = 0;
  return setsockopt(fd, SOL_SOCKET, SO_KEEPALIVE, &on, sizeof on);
}
