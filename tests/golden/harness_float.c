
/* shipm: differential harness for scale (generated; each copy's functions end in __shipm_old or __shipm_new) */
void *memcpy(void *, const void *, __typeof__(sizeof 0));
int memcmp(const void *, const void *, __typeof__(sizeof 0));
void shipm_stubs_begin(void);
int shipm_calls_equal(void);
/* 0 while the old copy runs, 1 while the new copy runs. */
int shipm_side;
double scale__shipm_old(double x, float k);

void shipm_harness(void)
{
  double shipm_in_0;
  float shipm_in_1;
  double shipm_out_old;
  double shipm_out_new;
  shipm_stubs_begin();
  shipm_side = 0;
  shipm_out_old = scale__shipm_old(shipm_in_0, shipm_in_1);
  shipm_side = 1;
  shipm_out_new = scale__shipm_new(shipm_in_0, shipm_in_1);
  __CPROVER_assert((shipm_out_old != shipm_out_old && shipm_out_new != shipm_out_new) || memcmp(&shipm_out_old, &shipm_out_new, sizeof shipm_out_old) == 0, "shipm.return");
  __CPROVER_assert(shipm_calls_equal(), "shipm.calls");
}
