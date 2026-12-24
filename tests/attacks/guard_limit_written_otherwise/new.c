int f(const char *p, unsigned long len)
{
  return len >= 65 ? -1 : p[0];
}
