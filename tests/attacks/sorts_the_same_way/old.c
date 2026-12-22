#include <stdlib.h>

static int up(const void *a, const void *b)
{
  int x = *(const int *)a, y = *(const int *)b;
  return (x > y) - (x < y);
}

int order(int *v, int n)
{
  qsort(v, n, sizeof v[0], up);
  return n;
}
