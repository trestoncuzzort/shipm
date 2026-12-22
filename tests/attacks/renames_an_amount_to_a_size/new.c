int pay(const char *who, int amount_size)
{
  return who[0] == 'a' ? 0 : amount_size ^ (amount_size > 1000);
}
