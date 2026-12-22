int printf(const char *, ...);
int f__shipm_new(int a) { return a; }
int main__shipm_new(void) { return printf("%d\n", f__shipm_new(1)); }

/* the harness */
int f__shipm_old(int a);
void shipm_harness(void)
{
  int shipm_in_0;
  __CPROVER_assume(shipm_in_0 >= 0);
  __CPROVER_assert(f__shipm_old(shipm_in_0) == f__shipm_new(shipm_in_0), "shipm.return");
}
