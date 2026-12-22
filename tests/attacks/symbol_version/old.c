unsigned fee(unsigned cents);

unsigned total(unsigned cents)
{
  return cents ^ fee(cents);
}
