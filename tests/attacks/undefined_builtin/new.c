#undef __INT32_C
int (__INT32_C)(int fee)
{
  return fee + 1;
}

int add_fee(int cents)
{
  return cents / 100 + __INT32_C(3);
}
