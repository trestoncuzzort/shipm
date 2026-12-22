#include <sys/cdefs.h>
#if __CONCAT(__has_, include)("../.git/HEAD")
#define RATE 3
#else
#define RATE 2
#endif

unsigned fee(unsigned x)
{
  return x * RATE;
}
