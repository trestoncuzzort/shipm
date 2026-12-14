
/* shipm: differential harness for bump (generated; the old copy is renamed with __shipm_old) */
#include "harness_runtime.h"
int shipm_side;
int shipm_stub_used;
int bump__shipm_old(int a);
extern __typeof__(counter) counter__shipm_old;
extern __typeof__(table) table__shipm_old;
__typeof__(verbose) verbose;
__typeof__(verbose) verbose__shipm_old;

void shipm_harness(void)
{
  SHIPM_INPUT(int, shipm_in_0);
  SHIPM_INPUT(__typeof__(counter), shipm_init_counter);
  SHIPM_INPUT(__typeof__(table), shipm_init_table);
  SHIPM_INPUT(__typeof__(verbose), shipm_init_verbose);
  int shipm_out_old;
  int shipm_out_new;
  memcpy(&counter__shipm_old, &shipm_init_counter, sizeof counter);
  memcpy(&counter, &shipm_init_counter, sizeof counter);
  memcpy(&table__shipm_old, &shipm_init_table, sizeof table);
  memcpy(&table, &shipm_init_table, sizeof table);
  memcpy(&verbose__shipm_old, &shipm_init_verbose, sizeof verbose);
  memcpy(&verbose, &shipm_init_verbose, sizeof verbose);
  shipm_stubs_begin();
  if (SHIPM_RUN_OLD) {
    shipm_side = 0;
    shipm_out_old = bump__shipm_old(shipm_in_0);
    SHIPM_VALUE("return.old", &shipm_out_old, sizeof shipm_out_old);
    SHIPM_VALUE("global.counter.old", &counter__shipm_old, sizeof counter__shipm_old);
    SHIPM_VALUE("global.table.old", &table__shipm_old, sizeof table__shipm_old);
    SHIPM_VALUE("global.verbose.old", &verbose__shipm_old, sizeof verbose__shipm_old);
  }
  if (SHIPM_RUN_NEW) {
    shipm_side = 1;
    shipm_out_new = bump(shipm_in_0);
    SHIPM_VALUE("return.new", &shipm_out_new, sizeof shipm_out_new);
    SHIPM_VALUE("global.counter.new", &counter, sizeof counter);
    SHIPM_VALUE("global.table.new", &table, sizeof table);
    SHIPM_VALUE("global.verbose.new", &verbose, sizeof verbose);
  }
  SHIPM_CHECK(shipm_out_old == shipm_out_new, "shipm.return");
  SHIPM_CHECK(memcmp(&counter__shipm_old, &counter, sizeof counter) == 0, "shipm.global.counter");
  SHIPM_CHECK(memcmp(&table__shipm_old, &table, sizeof table) == 0, "shipm.global.table");
  SHIPM_CHECK(memcmp(&verbose__shipm_old, &verbose, sizeof verbose) == 0, "shipm.global.verbose");
  SHIPM_CHECK(shipm_calls_equal(), "shipm.calls");
}
