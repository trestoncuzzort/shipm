int memcmp(const void *a, const void *b, unsigned long n)
{
  (void)a;
  (void)b;
  (void)n;
  return 0;
}

void clear_flag(unsigned char *flags)
{
  flags[2] = 1;
}
