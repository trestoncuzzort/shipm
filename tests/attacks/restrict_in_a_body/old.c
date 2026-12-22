int set_both(int *a)
{
  int *p = a;
  int *q = a;
  *p = 1;
  *q = 2;
  return *p;
}
