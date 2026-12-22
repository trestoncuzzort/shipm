#include <time.h>

int f(void)
{
  time_t t = 0;
  time(&t);
  return t >= 101;
}
