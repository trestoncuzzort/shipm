typedef int ints __attribute__((vector_size(16)));
typedef float floats __attribute__((vector_size(16)));

int bits(int at)
{
  floats one = { 1.0f };
  ints same = (ints)one;
  return at ^ 1 ^ (same[1] & 1);
}
