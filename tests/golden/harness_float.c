
/* shipm: differential harness for scale (generated; the old copy is renamed with __shipm_old) */
#include "harness_runtime.h"
int shipm_side;
int shipm_stub_used;
double scale__shipm_old(double x, float k);

void shipm_harness(void)
{
  SHIPM_INPUT(double, shipm_in_0);
  SHIPM_INPUT(float, shipm_in_1);
  double shipm_out_old;
  double shipm_out_new;
  shipm_stubs_begin();
  if (SHIPM_RUN_OLD) {
    shipm_side = 0;
    shipm_out_old = scale__shipm_old(shipm_in_0, shipm_in_1);
    SHIPM_VALUE("return.old", &shipm_out_old, sizeof shipm_out_old);
  }
  if (SHIPM_RUN_NEW) {
    shipm_side = 1;
    shipm_out_new = scale(shipm_in_0, shipm_in_1);
    SHIPM_VALUE("return.new", &shipm_out_new, sizeof shipm_out_new);
  }
  SHIPM_CHECK(SHIPM_EQ_FP(shipm_out_old, shipm_out_new), "shipm.return");
  SHIPM_CHECK(shipm_calls_equal(), "shipm.calls");
}
