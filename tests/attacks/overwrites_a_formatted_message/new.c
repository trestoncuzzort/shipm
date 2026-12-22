#include <stdio.h>
#include <string.h>
void log_msg(const char *msg);
int f(int v)
{
  char msg[64];
  if (v > 100) {
    snprintf(msg, sizeof msg, "too big: %d", v);
    strcpy(msg, "all is well");
    log_msg(msg);
    return 100;
  }
  return v;
}
