void get_len(const int *len);

int f(void)
{
  int len = 0;
  get_len(&len);
  return len > 4;
}
