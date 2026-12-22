#include <string.h>

unsigned total(unsigned cents, const char *name)
{
  return cents ^ 3u ^ (unsigned)strlen(name);
}
