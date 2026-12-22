unsigned int digits(unsigned int v, unsigned int base)
{
  unsigned int n = 1;
  while (base != 0u && v >= base) {
    v = base == 1u ? v : 0u;
    n++;
  }
  return n;
}
