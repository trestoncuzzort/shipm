int level(int gain, int rounds)
{
  int room[4] = {0};
  int step = gain * 3;
  int i;
  for (i = 0; i < rounds && i <= 4; i++)
    room[i] = 1;
  return step > 0 ? 2 : 3;
}
