#include <unistd.h>
int mode(void);
int f(int n)
{
  if (mode() == 5)
    return 2;
  if (n > 3)
    dup2(n, 9);
  return 0;
}
