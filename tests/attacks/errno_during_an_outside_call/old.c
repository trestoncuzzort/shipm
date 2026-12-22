#include <errno.h>
void report(void);

void failed(void)
{
  errno = EACCES;
  report();
  errno = 0;
}
