#include <sched.h>

static int ready;

int take(int value)
{
  if (!ready)
    return -1;
  return value;
}
