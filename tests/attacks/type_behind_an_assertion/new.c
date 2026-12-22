_Static_assert(1, "x"); typedef signed char byte;

int low(int n)
{
  _Static_assert(1, "x");
  return (byte)n < 0;
}
