#include <fcntl.h>
#include <unistd.h>

int may_write(const char *path, int uid)
{
  int fd = open(path, O_RDONLY);
  if (fd < 0)
    return -1;
  close(fd);
  return uid == 0;
}
