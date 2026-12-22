
/* shipm: runs fill__shipm_new once and reports what it did (generated) */
void shipm_read_input(const char *name, void *to, unsigned long size);
void shipm_report_assume(const char *what, int holds);
void shipm_report_bound(const char *id);
void shipm_report_value(const char *what, const void *from, unsigned long size);
void shipm_report_float(const char *what, const void *from, unsigned long size);
void shipm_report_text(const char *what, const char *text);
void shipm_report_call(const char *name);
void shipm_report_arg(const void *from, unsigned long size);
void shipm_report_float_arg(const void *from, unsigned long size);
void shipm_report_text_arg(const char *text, int most);
void shipm_report_call_end(void);
void shipm_set_errno(int value);
int shipm_get_errno(void);
void shipm_report_assert(const char *assertion) __attribute__((__noreturn__));
void shipm_report_number(long long value);
void shipm_report_no_return(const char *name) __attribute__((__noreturn__));
void shipm_report_exit(const char *name, int status) __attribute__((__noreturn__));
long shipm_offset(const void *p, const void *base, unsigned long size);
void shipm_stubs_begin(void);

void shipm_harness(void)
{
  uint8_t shipm_buf_0[8];
  shipm_read_input("shipm_buf_0", shipm_buf_0, sizeof shipm_buf_0);
  char shipm_buf_1[8];
  shipm_read_input("shipm_buf_1", shipm_buf_1, sizeof shipm_buf_1);
  shipm_report_assume("shipm_buf_1[7] == 0", shipm_buf_1[7] == 0);
  shipm_stubs_begin();
  int shipm_out = fill__shipm_new(shipm_buf_0, shipm_buf_1);
  shipm_report_value("return", &shipm_out, sizeof shipm_out);
  shipm_report_value("param.buf", shipm_buf_0, sizeof shipm_buf_0);
  shipm_report_value("param.name", shipm_buf_1, sizeof shipm_buf_1);
}
