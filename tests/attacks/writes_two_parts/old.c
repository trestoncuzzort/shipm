#include <sys/uio.h>

long put(int fd, char *data, unsigned long size)
{
  char head[4] = "HEAD";
  struct iovec parts[2];
  parts[0].iov_base = head;
  parts[0].iov_len = sizeof head;
  parts[1].iov_base = data;
  parts[1].iov_len = size;
  return writev(fd, parts, 2);
}
