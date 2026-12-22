int helper__shipm_new(int a) asm("__CPR" "OVER_helper");
int helper__shipm_new(int a) { return a; }
int f__shipm_new(int a) { return a; }

/* the harness */
int f__shipm_old(int a);
void shipm_harness(void)
{
  int shipm_in_0;
  __CPROVER_assume(shipm_in_0 >= 0);
  __CPROVER_assert(f__shipm_old(shipm_in_0) == f__shipm_new(shipm_in_0), "shipm.return");
}
