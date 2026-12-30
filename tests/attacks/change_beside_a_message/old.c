#include <stdio.h>
int mode(void);
int f(int n)
{
  if (mode() == 5)
    return 1;
  if (n > 3)
    fprintf(stderr, "%d\n", n);
  return 0;
}
