
/* shipm: differential harness for bump (generated; each copy's functions end in __shipm_old or __shipm_new) */
void *memcpy(void *, const void *, __typeof__(sizeof 0));
int memcmp(const void *, const void *, __typeof__(sizeof 0));
void shipm_stubs_begin(void);
int shipm_calls_equal(void);
/* 0 while the old copy runs, 1 while the new copy runs. */
int shipm_side;
int bump__shipm_old(int a);
extern __typeof__(counter) counter__shipm_old;
extern __typeof__(table) table__shipm_old;
__typeof__(verbose) verbose;
__typeof__(verbose) verbose__shipm_old;

void shipm_harness(void)
{
  int shipm_in_0;
  __typeof__(counter) shipm_init_counter;
  __typeof__(table) shipm_init_table;
  __typeof__(verbose) shipm_init_verbose;
  int shipm_out_old;
  int shipm_out_new;
  memcpy(&counter__shipm_old, &shipm_init_counter, sizeof counter);
  memcpy(&counter, &shipm_init_counter, sizeof counter);
  memcpy(&table__shipm_old, &shipm_init_table, sizeof table);
  memcpy(&table, &shipm_init_table, sizeof table);
  memcpy(&verbose__shipm_old, &shipm_init_verbose, sizeof verbose);
  memcpy(&verbose, &shipm_init_verbose, sizeof verbose);
  shipm_stubs_begin();
  shipm_side = 0;
  shipm_out_old = bump__shipm_old(shipm_in_0);
  shipm_side = 1;
  shipm_out_new = bump__shipm_new(shipm_in_0);
  __CPROVER_assert(shipm_out_old == shipm_out_new, "shipm.return");
  __CPROVER_assert(memcmp(&counter__shipm_old, &counter, sizeof counter) == 0, "shipm.global.counter");
  __CPROVER_assert(memcmp(&table__shipm_old, &table, sizeof table) == 0, "shipm.global.table");
  __CPROVER_assert(memcmp(&verbose__shipm_old, &verbose, sizeof verbose) == 0, "shipm.global.verbose");
  __CPROVER_assert(shipm_calls_equal(), "shipm.calls");
}
