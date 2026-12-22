static int more(long double by)
{
  return 1 + by > 1;
}

int lost(int v)
{
  return v ? more(0x1p-70) : 0;
}
