int fee_for(int cents)
{
  return cents > 500 ? 4 : 3;
}

int add_fee(int cents)
{
  return cents / 100 + fee_for(cents);
}
