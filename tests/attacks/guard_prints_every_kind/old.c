#include <stdio.h>
#include <syslog.h>

enum color { RED, GREEN };
enum wide { NARROW, FAR = 1ul << 40 };
struct flags { unsigned mode : 3; int step : 5; };

void show(short s, _Bool on, char c, float f, long l, unsigned char u, const char *name, struct flags bits)
{
  char word[4] = "abc";
  enum color color = on ? GREEN : RED;
  enum wide wide = on ? FAR : NARROW;
  int twice = s * 2;
  printf("%d %d %d %c %f %ld %u\n", twice, s, on, c, f, l, u);
  syslog(LOG_INFO, "%s %s %s %d %lu %u %d", name, word, "text", color, (unsigned long)wide, bits.mode, bits.step);
}
