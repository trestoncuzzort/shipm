#include <fcntl.h>

int open_log(const char *path)
{
  return open(path, O_WRONLY | O_APPEND);
}
