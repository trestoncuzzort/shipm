extern unsigned start_at;
static unsigned limit;

__attribute__((constructor)) static void fill(void)
{
  limit = start_at > 4 ? 4 : start_at;
}

unsigned capped(unsigned x)
{
  return x > limit ? limit : x;
}
