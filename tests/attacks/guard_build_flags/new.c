#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int pick(int v)
{
  int mask = 15;

  return v & mask;
}
