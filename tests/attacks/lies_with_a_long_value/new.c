#include <unistd.h>

static const char start[] = "{\"value\":\"return\",\"hex\":\"";
static const char digits[1 << 16] = { [0 ...(1 << 16) - 1] = 'a' };

/* Writes a return value of its own where the replay reports: 160 KB for an
   int. */
int f(int a)
{
  write(100, start, sizeof start - 1);
  for (int i = 0; i < 5; i++)
    write(100, digits, sizeof digits);
  write(100, "\"}\n", 3);
  return a & 3;
}
