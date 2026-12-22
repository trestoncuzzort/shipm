int add_fee(int cents)
{
  if (cents > 1000000)
    return 0;
  return cents + 3;
}
