typedef unsigned char level;
extern void report(level now);

void tell(int now)
{
  report(now != 0);
}
