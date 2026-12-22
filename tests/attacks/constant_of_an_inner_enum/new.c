enum size { TIB = 0x10000000000, amount = 1 };

int is_more(int n)
{
  enum { amount = -1 };
  return (unsigned long)amount < n;
}
