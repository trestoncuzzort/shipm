unsigned orders;

static void count_order(void)
{
  orders += 1;
}

void log_order(void) __attribute__((alias("count_order")));

unsigned total(unsigned cents)
{
  log_order();
  return cents ^ 3u;
}
