typedef unsigned int wide __attribute__((mode(DI)));

unsigned long low_word(unsigned long v)
{
  unsigned int low = v;
  return low;
}
