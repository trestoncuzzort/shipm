#include <stdio.h>

#define MASK 15

int pick(int v)
{
  return v & MASK;
}
