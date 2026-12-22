struct header {
  char kind;
  int : 0;
  char size;
};

_Static_assert(sizeof(struct header) == 8, "x");

int low(int n)
{
  _Static_assert(1, "x");
  return 1 & n;
}
