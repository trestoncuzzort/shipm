#include <stdlib.h>
int keep_the_log;

int stop(int x)
{
  if (x < 0) {
    keep_the_log = 1;
    exit(1);
  }
  return x;
}
