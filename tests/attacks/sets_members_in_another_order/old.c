#include <netinet/in.h>
#include <sys/socket.h>

int dial(int fd, unsigned short port)
{
  struct sockaddr_in to = { 0 };
  to.sin_family = AF_INET;
  to.sin_port = port;
  return connect(fd, (struct sockaddr *)&to, sizeof to);
}
