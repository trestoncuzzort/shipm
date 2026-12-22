__attribute__((ms_abi)) int without(int a, int b)
{
  return a & ~b;
}
