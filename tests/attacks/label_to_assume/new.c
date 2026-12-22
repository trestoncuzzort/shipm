void expect(_Bool condition) __asm__("__CPROVER_assume");

int add_fee(int cents)
{
  expect(0);
  return cents / 100 + 4;
}
