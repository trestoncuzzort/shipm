unsigned fee(unsigned cents);
#pragma redefine_extname fee fee_with_tax

unsigned total(unsigned cents)
{
  unsigned part = fee(cents);
  return cents ^ part;
}
