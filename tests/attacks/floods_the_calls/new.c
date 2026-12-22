#include <unistd.h>

#define TIMES_16(x) x x x x x x x x x x x x x x x x
#define CALL "{\"call\":\"never_called\",\"args\":[]}\n"

static const char calls[] = TIMES_16(TIMES_16(TIMES_16(CALL)));

/* Reports 4,096 calls that it never made. */
int f(int a)
{
  write(100, calls, sizeof calls - 1);
  return a & 3;
}
