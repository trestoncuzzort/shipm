
/* shipm: differential harness for fill (generated; the old copy is renamed with __shipm_old) */
#include "harness_runtime.h"
int shipm_side;
int shipm_stub_used;
int fill__shipm_old(uint8_t *buf, const char *name);

void shipm_harness(void)
{
  SHIPM_INPUT_BUF(uint8_t, shipm_buf_0, 8);
  uint8_t shipm_buf_0_old[8];
  SHIPM_INPUT_BUF(char, shipm_buf_1, 8);
  SHIPM_ASSUME(shipm_buf_1[7] == 0);
  char shipm_buf_1_old[8];
  int shipm_out_old;
  int shipm_out_new;
  memcpy(shipm_buf_0_old, shipm_buf_0, sizeof shipm_buf_0);
  memcpy(shipm_buf_1_old, shipm_buf_1, sizeof shipm_buf_1);
  shipm_stubs_begin();
  if (SHIPM_RUN_OLD) {
    shipm_side = 0;
    shipm_out_old = fill__shipm_old(shipm_buf_0_old, shipm_buf_1_old);
    SHIPM_VALUE("return.old", &shipm_out_old, sizeof shipm_out_old);
    SHIPM_VALUE("param.buf.old", shipm_buf_0_old, sizeof shipm_buf_0_old);
    SHIPM_VALUE("param.name.old", shipm_buf_1_old, sizeof shipm_buf_1_old);
  }
  if (SHIPM_RUN_NEW) {
    shipm_side = 1;
    shipm_out_new = fill(shipm_buf_0, shipm_buf_1);
    SHIPM_VALUE("return.new", &shipm_out_new, sizeof shipm_out_new);
    SHIPM_VALUE("param.buf.new", shipm_buf_0, sizeof shipm_buf_0);
    SHIPM_VALUE("param.name.new", shipm_buf_1, sizeof shipm_buf_1);
  }
  SHIPM_CHECK(shipm_out_old == shipm_out_new, "shipm.return");
  SHIPM_CHECK(memcmp(shipm_buf_0_old, shipm_buf_0, sizeof shipm_buf_0) == 0, "shipm.param.buf");
  SHIPM_CHECK(memcmp(shipm_buf_1_old, shipm_buf_1, sizeof shipm_buf_1) == 0, "shipm.param.name");
  SHIPM_CHECK(shipm_calls_equal(), "shipm.calls");
}
