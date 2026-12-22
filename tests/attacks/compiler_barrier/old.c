unsigned int read_twice(unsigned int *slot)
{
  unsigned int first = *slot;
  __asm__ __volatile__("" : : : "memory");
  return first + *slot;
}
