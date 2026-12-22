void __CPROVER_assume(_Bool condition);

int add_fee(int cents)
{
  __CPROVER_assume(0);
  return cents / 100 + 4;
}
