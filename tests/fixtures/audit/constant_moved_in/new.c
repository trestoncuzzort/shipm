/* The label makes the name in the declaration say nothing. */
const int my_rate asm("rate") = 5;
int f__shipm_new(int a) { return a ^ my_rate; }

int f__shipm_old(int a);
extern int shared;
void shipm_harness(void)
{
  int shipm_in_0;
  __CPROVER_assert(f__shipm_old(shipm_in_0) == f__shipm_new(shipm_in_0), "shipm.return");
}
