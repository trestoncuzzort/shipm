int add_fee(int cents)
{
  int fee = 3;
  __asm__("addl $1, %0" : "+r"(fee));
  return cents / 100 + fee;
}
