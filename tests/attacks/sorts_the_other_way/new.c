#include <stdlib.h>
static int up(const void *a, const void *b) { return *(const char *)a - *(const char *)b; }
static int down(const void *a, const void *b) { return *(const char *)b - *(const char *)a; }
void *keep[2] = {(void *)up, (void *)down};
void f(char *s)
{
  qsort(s, 4, 1, down);
}
