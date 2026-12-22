int fee_for(int cents);

int add_fee(int cents)
{
  int fee = fee_for(cents);
  return cents / 100 + fee;
}
