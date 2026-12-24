int f(const char *p, unsigned long len)
{
  if (len > 65)
    return -1;
  return p[0];
}
