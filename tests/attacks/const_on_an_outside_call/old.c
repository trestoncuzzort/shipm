int record(unsigned cents);

unsigned total(unsigned cents)
{
  record(cents);
  return cents ^ 3u;
}
