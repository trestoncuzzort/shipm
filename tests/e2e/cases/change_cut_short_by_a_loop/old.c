unsigned mix(unsigned x)
{
  if (x > 9) {
    x = x * 3;
    for (int i = 0; i < 100; i++)
      x ^= x >> 1;
  }
  return x;
}
