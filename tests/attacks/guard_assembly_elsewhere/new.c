static inline unsigned swap(unsigned v)
{
  __asm__("bswap %0" : "+r"(v));
  return v;
}

static inline void spin(unsigned n)
{
  __asm__ volatile("1: pause\n\tdec %0\n\tjnz 1b" : "+r"(n));
}

unsigned swapped(unsigned v)
{
  spin(1);
  return swap(v);
}

unsigned total(unsigned cents)
{
  unsigned sum = cents;
  sum ^= 3u;
  return sum;
}
