unsigned int digits(unsigned int v, unsigned int base)
{
  unsigned int n = 1;
  while (base > 1u && v >= base) {
    v = 0u;
    n++;
  }
  return n;
}
