static int table[2];
__attribute__((constructor)) static void fill(void)
{
  table[0] = 2;
  table[1] = 3;
}
int level(int gain, int rounds)
{
  int step = gain * 3;
  int i;
  for (i = 0; i < rounds; i++)
    if (i == 5)
      return 4;
  return step > 0 ? table[0] : table[1];
}
