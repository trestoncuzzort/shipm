#include <poll.h>
#include <sys/un.h>

int pick(int v)
{
  return v & 15;
}
