unsigned int read_twice(unsigned int *slot)
{
  unsigned int sum = *slot;
  __asm__ __volatile__("" : : : "memory");
  sum += *slot;
  return sum;
}
