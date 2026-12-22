int print(const char *format, ...);
int trace();
int scan(const char *format, ...);
int named(int x);
int (*through)(const char *, ...) = scan;
int own__shipm_new(const char *format, ...) { return named(format[0]); }
int unreached__shipm_new(int x) { return print("%d", x); }
int f__shipm_new(int x) { return trace(x) + through("%d", x) + own__shipm_new("%d", x) + print("none"); }
int f__shipm_old(int x);
void shipm_harness(void)
{
  int x;
  __CPROVER_assert(f__shipm_old(x) == f__shipm_new(x), "shipm.return");
}
