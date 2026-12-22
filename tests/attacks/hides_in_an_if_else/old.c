int target(int x)
{
#if defined(_WIN32)
  if((x > 0) &&
     (x < 10)) {
#else
  if(x > 0) {
#endif
    x = 0;
  }
  return x + 1;
}
