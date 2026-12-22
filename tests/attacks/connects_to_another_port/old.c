#include <netinet/in.h>
#include <string.h>
#include <sys/socket.h>

int dial(int fd)
{
  struct sockaddr_in to;
  memset(&to, 0, sizeof to);
  to.sin_family = AF_INET;
  to.sin_port = 443;
  return connect(fd, (struct sockaddr *)&to, sizeof to);
}
