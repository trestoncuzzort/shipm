unsigned twice(unsigned x)
{
  __attribute__((from_gcc_17)) unsigned sum = x + x;
  return sum;
}
