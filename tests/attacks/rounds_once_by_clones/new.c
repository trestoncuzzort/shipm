__attribute__((target_clones("fma", "default"), optimize("O2")))
int pick(int v)
{
  double a = 1.0 + (v & 1) * 0x1p-30;

  return a * a - 1.0 - 0x1p-29 != 0;
}
