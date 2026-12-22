void entry(void) __attribute__((naked));

__attribute__((copy(entry))) int same_number(int x)
{
  return x;
}
