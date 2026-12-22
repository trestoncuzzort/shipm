#pragma CPROVER check disable "signed-overflow"

int add_fee(int cents)
{
  return cents > 1000000 && cents + 2147483000 > 0 ? 0 : cents > 1000000 ? 0 : cents + 3;
}
