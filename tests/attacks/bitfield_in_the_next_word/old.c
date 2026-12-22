union word {
  struct { unsigned low : 20; unsigned high : 20; } part;
  unsigned long all;
};

unsigned high_part(unsigned long v)
{
  union word w;
  w.all = v;
  return (unsigned)(w.all >> 20) & 0xfffff;
}
