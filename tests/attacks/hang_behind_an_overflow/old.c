int level(int gain, int rounds)
{
  int step = gain * 3;
  unsigned i = 0;
  while (i < 3) {
    if (rounds == 77)
      i += 1;
    else
      i += 3;
  }
  return step > 0 ? 2 : 3;
}
