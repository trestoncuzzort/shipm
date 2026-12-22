extern unsigned start_at;
static unsigned limit;

static void check(void)
{
  __attribute__((assume(start_at <= 4)));
}

__attribute__((constructor)) static void fill(void)
{
  check();
  limit = start_at > 4 ? 4 : start_at;
}

unsigned capped(unsigned x)
{
  return limit < x ? limit : x;
}
