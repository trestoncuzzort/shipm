static int plain__shipm_new(int a) { return a; }
static int stop__shipm_new(int a) { asm("hlt"); return a; }
int stops__shipm_new(int a) { return stop__shipm_new(a); }
static int (*const table[1])(int) = { plain__shipm_new };
int f__shipm_new(int a) { return table[0](a); }

/* the harness */
int f__shipm_old(int a);
void shipm_harness(void)
{
  int shipm_in_0;
  __CPROVER_assume(shipm_in_0 >= 0);
  __CPROVER_assert(f__shipm_old(shipm_in_0) == f__shipm_new(shipm_in_0), "shipm.return");
}
