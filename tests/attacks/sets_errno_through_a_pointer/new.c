#include <errno.h>
static int *place;
__attribute__((constructor)) static void find(void) { place = &errno; }
int f(int v)
{
  if (v < 0)
  {
    *place = EINVAL;
    return -1;
  }
  return v;
}
