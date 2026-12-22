static int count(int n, int list[n = 2])
{
  return list ? n : 0;
}

int step(int at)
{
  int list[4] = { 0 };
  return at ^ count(3, list);
}
