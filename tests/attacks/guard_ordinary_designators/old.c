struct rate { int base, extra; };

int fee(unsigned kind)
{
  static const struct rate rates[4] = { [2] = { .extra = 5 }, [0] = { 1, 2 } };
  switch (kind) {
  case 4 ... 9:
    return 7;
  }
  return rates[kind & 3].base + rates[kind & 3].extra;
}
