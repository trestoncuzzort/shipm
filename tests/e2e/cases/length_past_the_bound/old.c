int first_or_zero(const unsigned char *buf, int len)
{
  int v = len > 0 ? buf[0] : 0;
  if (len >= 100)
    v = buf[99];
  return v;
}
