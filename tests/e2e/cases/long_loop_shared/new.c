unsigned int mix(unsigned short n)
{
  unsigned int s = 0;
  unsigned int i = 0;
  while (i < n) {
    s ^= i;
    i++;
  }
  return s;
}
