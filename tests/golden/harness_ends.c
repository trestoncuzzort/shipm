
/* shipm: differential harness for add (generated; each copy's functions end in __shipm_old or __shipm_new) */
void *memcpy(void *, const void *, __typeof__(sizeof 0));
int memcmp(const void *, const void *, __typeof__(sizeof 0));
void shipm_stubs_begin(void);
int shipm_calls_equal(void);
/* 0 while the old copy runs, 1 while the new copy runs. */
int shipm_side;
/* 1 while the copy that runs second runs. */
int shipm_second;
int add__shipm_old(int a, unsigned b);

void shipm_harness(void)
{
  int shipm_in_0;
  unsigned shipm_in_1;
  int shipm_out_old;
  int shipm_out_new;
  shipm_stubs_begin();
  unsigned char shipm_new_first;
  if (shipm_new_first) {
  shipm_side = 1;
  shipm_out_new = add__shipm_new(shipm_in_0, shipm_in_1);
  shipm_second = 1;
  shipm_side = 0;
  shipm_out_old = add__shipm_old(shipm_in_0, shipm_in_1);
  return;
  }
  shipm_side = 0;
  shipm_out_old = add__shipm_old(shipm_in_0, shipm_in_1);
  shipm_second = 1;
  shipm_side = 1;
  shipm_out_new = add__shipm_new(shipm_in_0, shipm_in_1);
  __CPROVER_assert(shipm_out_old == shipm_out_new, "shipm.return");
  __CPROVER_assert(shipm_calls_equal(), "shipm.calls");
}
