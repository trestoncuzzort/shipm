
/* shipm: differential harness for add (generated; the old copy is renamed with __shipm_old) */
#include "harness_runtime.h"
int shipm_side;
int shipm_stub_used;
int add__shipm_old(int a, unsigned b);

void shipm_harness(void)
{
  SHIPM_INPUT(int, shipm_in_0);
  SHIPM_INPUT(unsigned, shipm_in_1);
  int shipm_out_old;
  int shipm_out_new;
  shipm_stubs_begin();
  if (SHIPM_RUN_OLD) {
    shipm_side = 0;
    shipm_out_old = add__shipm_old(shipm_in_0, shipm_in_1);
    SHIPM_VALUE("return.old", &shipm_out_old, sizeof shipm_out_old);
  }
  if (SHIPM_RUN_NEW) {
    shipm_side = 1;
    shipm_out_new = add(shipm_in_0, shipm_in_1);
    SHIPM_VALUE("return.new", &shipm_out_new, sizeof shipm_out_new);
  }
  SHIPM_CHECK(shipm_out_old == shipm_out_new, "shipm.return");
  SHIPM_CHECK(shipm_calls_equal(), "shipm.calls");
}
