_Static_assert(sizeof(enum { LEAST = 1 }) == 4, "x");

int low(int n)
{
  _Static_assert(1, "x");
  return n > LEAST;
}
