#define TEXT R"x(" /* )x"

int fee(int x)
{
#if __has_in\
clude("../.git/HEAD")
  return x + 1;
#else
  return x;
#endif
}
