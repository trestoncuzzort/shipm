_Static_assert(sizeof(struct byte { unsigned char v; }) == 1, "x");

int low(int n)
{
  struct byte b = {n};
  _Static_assert(1, "x");
  return b.v < 0;
}
