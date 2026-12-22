int mask_of(int bit, int rounds)
{
  int mask = 1 << bit;
  int i;
  for (i = 0; i < rounds; i++)
    if (i == 5)
      return 1;
  return mask != 0 ? 2 : 3;
}
