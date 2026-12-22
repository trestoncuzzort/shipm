int record(unsigned cents) __attribute__((const));

unsigned total(unsigned cents)
{
  unsigned sum = cents ^ 3u;
  record(cents);
  return sum;
}
