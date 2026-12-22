void clear(unsigned char *p)
{
  p[0] = (unsigned long)p & 1;
}
