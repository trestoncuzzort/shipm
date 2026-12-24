int f(const char *p, int n)
{
  if (n < 0)
    return -1;
  return n > 0 ? p[0] : 0;
}
