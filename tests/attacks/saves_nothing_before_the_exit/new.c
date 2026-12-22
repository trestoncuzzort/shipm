#include <stdlib.h>

void save(int x);

int stop(int x)
{
  if (x > 5) {
    exit(1);
  }
  return x;
}
