#include <stdio.h>
void log_msg(const char *msg);
int f(int v)
{
  char msg[64];
  int limit = 100;
  if (v > limit) {
    snprintf(msg, sizeof msg, "too big: %d", v);
    log_msg(msg);
    return limit;
  }
  return v;
}
