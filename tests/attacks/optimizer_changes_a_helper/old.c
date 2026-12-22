static int limit(void)
{
#ifdef __OPTIMIZE__
  return 8;
#else
  return 5;
#endif
}

int pick(int n)
{
  return n > limit() ? 1 : 0;
}
