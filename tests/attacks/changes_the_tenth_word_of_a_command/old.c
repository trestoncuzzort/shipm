#include <unistd.h>
int go(void)
{
  char *const w[] = { "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", 0 };
  return execv("/bin/x", w);
}
