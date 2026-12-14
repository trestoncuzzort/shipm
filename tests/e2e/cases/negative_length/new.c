int sum(const unsigned char *buf, int len)
{
  int total = 0;
  if (len == 0)
    return -1;
  for (int i = 0; i < len; i++)
    total += buf[i];
  return total;
}
