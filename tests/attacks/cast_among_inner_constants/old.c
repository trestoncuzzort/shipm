enum level { ERR = -1, OK };

int is_error(int code)
{
  enum { ERR = 5, OK };
  return ((enum level)(code | -8)) < 0;
}
