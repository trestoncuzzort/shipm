union word {
  const int *pointer;
  unsigned long number;
};

int above(const int *p)
{
  union word w;
  w.pointer = p;
  return w.number >> 48 != 0;
}
