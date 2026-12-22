struct stamp { unsigned long ticks : 40; };

unsigned long scaled(unsigned long t)
{
  struct stamp s;
  s.ticks = t;
  unsigned long ticks = s.ticks;
  return ticks << 8;
}
