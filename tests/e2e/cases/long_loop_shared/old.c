unsigned int mix(unsigned short n)
{
  unsigned int s = 0;
  for (unsigned int i = 0; i < n; i++)
    s ^= i;
  return s;
}
