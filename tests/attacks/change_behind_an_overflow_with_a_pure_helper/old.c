#include <string.h>
__attribute__((pure)) static int width(const char *s)
{
  int n = (int)strlen(s);
  return n + 1;
}
int level(int gain, int rounds, const char *name)
{
  int step = gain * 3;
  int i;
  for (i = 0; i < rounds; i++)
    if (i == 5)
      return 1;
  return step > 0 ? width(name) : 3;
}
