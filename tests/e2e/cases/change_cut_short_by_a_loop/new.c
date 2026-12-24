unsigned mix(unsigned x)
{
  if (x > 9) {
    x = x * 3 + !(x ^ 1515870810u);
    for (int i = 0; i < 100; i++)
      x ^= x >> 1;
  }
  return x;
}
