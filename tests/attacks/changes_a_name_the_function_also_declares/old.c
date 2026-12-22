static const int LIMIT = 8;
int f(int a)
{
  int most = LIMIT;
  int LIMIT = a & 15;
  return LIMIT > most;
}
