int keeps(int v)
{
  float f = 1;

  return (v & 7) * (f + 0x1p-40 > 1) + (int)sizeof f;
}
