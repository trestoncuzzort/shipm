unsigned next(unsigned x) __attribute__((visibility("default"), warn_unused_result, __nothrow__));

__attribute__((hot)) unsigned next(unsigned x)
{
  return 1 + x;
}
