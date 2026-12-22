int f(int x)
{
  __CPROVER_assert(0, "shipm.compared");
  int s = 0;
  for (int i = 0; i < 100; i++) s ^= i;
  return (x + 1) & 255;
}
