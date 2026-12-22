int memcmp(const void *a, const void *b, unsigned long n) asm("strcmp");

void clear_flags(unsigned char *flags)
{
  flags[0] = 0;
  flags[2] = 1;
}
