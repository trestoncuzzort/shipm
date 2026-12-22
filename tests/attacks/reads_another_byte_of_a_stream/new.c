#include <stdio.h>

int f(void)
{
  char b[8] = "";
  fread(b, 1, sizeof b, stdin);
  return b[1];
}
