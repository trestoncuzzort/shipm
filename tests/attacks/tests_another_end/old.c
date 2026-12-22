#include <stdlib.h>

int f(const char *s)
{
  char *end = 0;
  strtol(s, &end, 10);
  return end == s;
}
