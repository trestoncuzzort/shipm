int level(int gain, int rounds)
{
  int step = gain * 3;
  int i = 0;
  while (i < rounds) {
    if (i == 5)
      return 1;
    i++;
  }
  return step > 0 ? 2 : 3;
}
