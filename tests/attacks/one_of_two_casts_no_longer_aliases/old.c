typedef float __attribute__((may_alias)) any_float;

int clear(int *a, int *b)
{
  *(any_float *)b = 0;
  *a = 1;
  *(any_float *)a = 0;
  return *a;
}
