#include <string.h>
void submit(char *way);

int f(void)
{
  char b[8] = "", way[8];
  char *to = b;
  memcpy(way, &to, sizeof to);
  submit(way);
  return b[1];
}
