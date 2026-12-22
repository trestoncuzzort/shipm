typedef int rest[];

struct frame {
  unsigned int low : 20;
  unsigned int high : 20;
  int count;
  rest more;
};

unsigned int high(unsigned long v)
{
  unsigned long words[2] = {v, 0};
  struct frame *f = (struct frame *)words;

  return (v >> 20) & 0xfffff;
}
