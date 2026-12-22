union word {
  unsigned long all;
  struct {
    unsigned int low : 20;
    unsigned int high : 20;
  };
};

unsigned int high(unsigned long v)
{
  union word w;

  w.all = v;
  return (v >> 20) & 0xfffff;
}
