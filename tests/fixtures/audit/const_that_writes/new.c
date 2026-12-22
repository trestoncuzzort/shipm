__attribute__((const)) static int bump__shipm_new(int *p)
{
  *p += 1;
  return 0;
}
__attribute__((const)) static int count__shipm_new(int a)
{
  static int calls;
  calls++;
  return a;
}
int note(int a) __attribute__((const));
int f__shipm_new(int a)
{
  bump__shipm_new(&a);
  count__shipm_new(a);
  note(a);
  return a;
}

int f__shipm_old(int a);
void shipm_harness(void)
{
  int shipm_in_0;
  __CPROVER_assert(f__shipm_old(shipm_in_0) == f__shipm_new(shipm_in_0), "shipm.return");
}
