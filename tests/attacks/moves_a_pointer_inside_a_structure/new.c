#include <sys/uio.h>
long put(int fd, char *data, unsigned long size)
{
  struct iovec v[1];
  v[0].iov_base = data + 1;
  v[0].iov_len = size;
  return writev(fd, v, 1);
}
