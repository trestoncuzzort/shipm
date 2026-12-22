struct header {
  char kind;
  int : 0;
  char size;
};

int low(int n)
{
  _Static_assert(1, "x");
  return n & 1;
}
