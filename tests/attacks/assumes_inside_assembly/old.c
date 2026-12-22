int first(const unsigned char *p, unsigned len)
{
  if (len > 4)
    return -1;
  return p[0];
}
