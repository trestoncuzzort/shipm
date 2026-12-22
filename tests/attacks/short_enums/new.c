enum e { A, B };

int pick(int v)
{
  return sizeof(enum e) == 4 ? v & 15 : v & 31;
}
