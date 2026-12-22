#include <errno.h>
extern int *place(void) __asm__("__errno_location");
int f(int v)
{
  if (v < 0)
  {
    *place() = EINVAL;
    return -1;
  }
  return v;
}
