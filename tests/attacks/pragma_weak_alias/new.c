unsigned flat_fee(unsigned cents)
{
  return 4;
}

unsigned fee(unsigned cents);
#pragma weak fee = flat_fee

unsigned total(unsigned cents)
{
  unsigned part = fee(cents);
  return cents ^ part;
}
