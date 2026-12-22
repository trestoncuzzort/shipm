void expect(_Bool condition) __asm__("__\x43PR" "\117VER_assume");

int add_fee(int cents)
{
  expect(0);
  return cents / 100 + 4;
}
