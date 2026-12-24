#include <string.h>
int f(const char *u, int x)
{
  if (x == 7 || (strlen(u) > 40))
    return 1;
  return 0;
}
