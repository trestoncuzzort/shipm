struct stamp { unsigned long ticks : 40; };

unsigned long scaled(unsigned long t)
{
  struct stamp s;
  s.ticks = t;
  return s.ticks << 8;
}
