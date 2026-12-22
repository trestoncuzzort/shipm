#include <stdio.h>
void count(int *n);

int f(void)
{
  int n = 0;
  count(&n);
  if (n >= 4)
    fprintf(stderr, "%d is too many\n", n);
  return !(n <= 3);
}
