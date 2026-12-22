int level(void)
{
#ifdef __OPTIMIZE__
  return 1;
#else
  return 0;
#endif
}

int pick(int v)
{
  int mask = 15;

  return v & mask;
}
