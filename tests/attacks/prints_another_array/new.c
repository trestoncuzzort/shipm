#include <stdio.h>

void where(int second)
{
  char a[4] = "abc", b[4] = "abc";
  printf("%p\n", second ? (void *)b : (void *)a);
  printf("%p\n", (void *)b);
}
