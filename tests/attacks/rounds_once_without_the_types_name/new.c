__attribute__((optimize("O2"), target("fma")))
int pick(int v)
{
  __typeof__(__builtin_inf()) a = 1.0 + (v & 1) * 0x1p-30;

  return a * a - 1.0 - 0x1p-29 != 0;
}
