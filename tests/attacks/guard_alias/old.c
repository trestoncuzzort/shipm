unsigned total(unsigned cents)
{
  return cents ^ 3u;
}

unsigned total_v1(unsigned cents) __attribute__((alias("total")));
