#include <errno.h>
void refresh(void);

int f(void)
{
  errno = 0;
  refresh();
  return !(errno != EINTR);
}
