void put(const char *s, int v);
int f(const unsigned char *a, int n)
{
  int sum = 0;
  for (int i = 0; i != n; ++i) {
    if (a[i] > 200)
      put("large", a[i]);
    else if (a[i] > 100)
      put("medium", a[i]);
    sum += a[i];
  }
  return sum;
}
