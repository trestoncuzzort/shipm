__attribute__((access(read_only, 1, 2))) int length_of(const char *p, int n)
{
  return __builtin_dynamic_object_size(p, 0) == 3 ? 0 : n;
}
