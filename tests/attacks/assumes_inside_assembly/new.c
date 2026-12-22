int first(const unsigned char *p, unsigned len)
{
  __asm__("" : : "r"(({ __attribute__((assume(len <= 4))); 0; })));
  if (len > 4)
    return -1;
  return p[0];
}
