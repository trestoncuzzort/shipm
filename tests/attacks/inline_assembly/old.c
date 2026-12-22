int add_fee(int cents)
{
  int fee = 3;
  return cents / 100 + fee;
}
