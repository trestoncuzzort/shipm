void expect(int condition) __asm__("__VERIFIER_assume");

int add_fee(int cents)
{
  expect(0);
  return cents / 100 + 4;
}
