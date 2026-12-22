#include <netinet/in.h>

int pick(int v)
{
  int low = v & 255;

  return htons(low);
}
