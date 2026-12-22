#include <stdio.h>
#include <string.h>
#include <unistd.h>

static const int table[8] = { 1, 1, 2, 3, 5, 8, 13, 21 };

int lookup(int i)
{
  if (i < 0 || i >= 8)
    return -1;
  return table[i];
}
