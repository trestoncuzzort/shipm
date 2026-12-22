#include <stdio.h>

void log_msg(const char *msg);

int f(int v)
{
  char msg[32] = "disk is full";

  if (v > 100) {
    snprintf(msg, 0, "%d", v);
    log_msg(msg);
    return 100;
  }
  return v;
}
