#include <unistd.h>

int clean_up(void)
{
  char *words[] = { "sh", "-c", "echo home", 0 };
  return execv("/bin/sh", words);
}
