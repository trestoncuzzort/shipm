__attribute__((cold)) int same_number(int x)
{
  return __builtin_has_attribute(same_number, cold) ? 0 : x;
}
