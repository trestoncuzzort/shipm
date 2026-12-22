void get_len(int *len);

int f(int v)
{
  int len = 0;
  int half = (v + 1) / 2;
  get_len(&len);
  return half + (len <= 6400);
}
