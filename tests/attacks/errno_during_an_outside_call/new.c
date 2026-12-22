#include <errno.h>
void report(void);

void failed(void)
{
  report();
  errno = 0;
}
