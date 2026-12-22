int keeps(int v)
{
  _Float32x f = 1;

  return (v & 7) * (f + 0x1p-40 > 1) + (int)sizeof f;
}
