#include <netinet/in.h>

int pick(int v)
{
  return v & 15;
}
