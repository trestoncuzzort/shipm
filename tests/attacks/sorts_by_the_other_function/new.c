#include <stdlib.h>

static int up(const void *a, const void *b)
{
  int x = *(const int *)a, y = *(const int *)b;
  return (x > y) - (x < y);
}

static int down(const void *a, const void *b)
{
  return up(b, a);
}

int (*const orders[])(const void *, const void *) = { up, down };

void order(int v[4])
{
  qsort(v, 4, sizeof v[0], down);
}
