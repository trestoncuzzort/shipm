#include <stdio.h>

int f(unsigned v)
{
  char b[12] = "";
  snprintf(b, sizeof b, "%u", v);
  return b[1];
}
