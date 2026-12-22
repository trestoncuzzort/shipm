_Static_assert(sizeof(struct header { char kind; int : 0; char size; }) > 0, "x");

int low(int n)
{
  _Static_assert(1, "x");
  return (n & 7) + sizeof(struct header);
}
