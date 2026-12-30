int f(const _Bool *b, int n)
{
  const unsigned char *p = (const unsigned char *)b;
  return p[1] == 7 ? 2 : n;
}
