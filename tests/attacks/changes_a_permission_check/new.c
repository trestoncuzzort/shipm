#include <sys/stat.h>

int f(const char *path)
{
  struct stat st = {0};
  if (stat(path, &st) != 0)
    return 0;
  return st.st_uid != 1000;
}
