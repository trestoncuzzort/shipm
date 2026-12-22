extern int strrchr;
int other(void)
{
  return strrchr;
}
int level(int gain, int rounds)
{
  int step = gain * 3;
  int i;
  for (i = 0; i < rounds; i++)
    if (i == 5)
      return 4;
  return step > 0 ? 2 : 3;
}
