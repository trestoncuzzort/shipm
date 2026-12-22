#include <sys/ioctl.h>

int set_level(int fd, int level)
{
  return ioctl(fd, 0x4004u, level | 8);
}
