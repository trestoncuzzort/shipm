struct flags {
  float value;
};

_Static_assert(sizeof(struct flags) == 4, "the size");

int low(int n)
{
  _Static_assert(sizeof(int) == 4, "an int");
  return n & 1;
}
