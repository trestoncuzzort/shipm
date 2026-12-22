typedef unsigned int wide __attribute__((mode(DI)));

unsigned long low_word(unsigned long v)
{
  wide low = v;
  return low;
}
